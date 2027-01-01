use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use crossterm::{
    cursor::MoveTo,
    event::{self, Event, KeyCode},
    execute,
    style::{Color as CtColor, Print, ResetColor, SetBackgroundColor, SetForegroundColor},
    terminal::{Clear as TermClear, ClearType, disable_raw_mode, enable_raw_mode},
};
use image::{GenericImageView, ImageFormat, ImageReader, imageops::FilterType};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
};

use crate::util::tui::{self, ResumeMode};
use crate::{App, integration::probe::TerminalImageProtocol};

/// Failure while rendering a full-screen image preview. `Display` is the
/// reason shown after "image preview failed: ".
#[derive(Debug, thiserror::Error)]
pub(crate) enum ImageError {
    #[error("no images to preview")]
    NoImages,
    #[error("SVG could not be rendered with resvg")]
    SvgRender,
    #[error("unsupported protocol")]
    UnsupportedProtocol,
    #[error("sixel image error: {0}")]
    SixelImage(String),
    #[error("sixel encode error: {0}")]
    SixelEncode(String),
    #[error(transparent)]
    Decode(#[from] image::ImageError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Kitty Graphics Protocol image IDs for the app's two independent, concurrently
/// visible native-protocol overlays. Distinct IDs let each be cleared with
/// `clear_kitty_pane_image` without deleting the other's placement.
pub(crate) const KITTY_IMAGE_ID_PREVIEW: u32 = 1;
pub(crate) const KITTY_IMAGE_ID_HELP_LOGO: u32 = 2;

/// Box-filter average of one halfblock pixel cell.
/// `cell_x` and `cell_y` are in scaled-render-pixel coordinates
/// (render_w × render_h).  Returns the averaged Color::Rgb.
fn avg_pixel(
    rgb: &[u8],
    img_w: u32,
    img_h: u32,
    render_w: u32,
    render_h: u32,
    cell_x: u32,
    cell_y: u32,
) -> Color {
    // Map cell rectangle -> source rectangle (fixed-point, exclusive end)
    let src_x0 = (cell_x * img_w / render_w).min(img_w - 1);
    let src_x1 = ((cell_x + 1) * img_w / render_w).min(img_w).max(src_x0 + 1);
    let src_y0 = (cell_y * img_h / render_h).min(img_h - 1);
    let src_y1 = ((cell_y + 1) * img_h / render_h).min(img_h).max(src_y0 + 1);

    let mut r_sum = 0u32;
    let mut g_sum = 0u32;
    let mut b_sum = 0u32;
    let mut count = 0u32;

    for py in src_y0..src_y1 {
        for px in src_x0..src_x1 {
            let idx = ((py * img_w + px) * 3) as usize;
            if idx + 2 < rgb.len() {
                r_sum += rgb[idx] as u32;
                g_sum += rgb[idx + 1] as u32;
                b_sum += rgb[idx + 2] as u32;
                count += 1;
            }
        }
    }

    if count == 0 {
        return Color::Black;
    }
    Color::Rgb(
        (r_sum / count) as u8,
        (g_sum / count) as u8,
        (b_sum / count) as u8,
    )
}

impl App {
    fn supports_image_slideshow_path(&self, path: &Path) -> bool {
        Self::is_image_file(path) || (self.integration_active("resvg") && Self::is_svg_file(path))
    }

    fn slideshow_images(&self) -> Vec<PathBuf> {
        self.active_panel_state()
            .entries
            .iter()
            .map(|e| e.path())
            .filter(|path| self.supports_image_slideshow_path(path))
            .collect()
    }

    fn renderable_image_path(path: &PathBuf) -> Result<PathBuf, ImageError> {
        if Self::is_svg_file(path) {
            return Self::svg_to_temp_png(path, None).ok_or(ImageError::SvgRender);
        }
        Ok(path.clone())
    }

    fn svg_to_temp_png(
        path: &PathBuf,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Option<PathBuf> {
        if !Self::is_svg_file(path) {
            return None;
        }

        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        let hash = hasher.finish();
        let output_path =
            crate::util::tmp::session_cache_dir()?.join(format!("svg_{hash:016x}.png"));
        let _ = fs::remove_file(&output_path);

        let mut cmd = Command::new("resvg");
        cmd.arg(path).arg(&output_path);
        let rendered = crate::util::command::output_with_limits(
            cmd,
            crate::util::command::CaptureLimits {
                timeout: Duration::from_secs(10),
                cancel,
                ..Default::default()
            },
        )
        .is_ok_and(|out| out.status.success());
        if !rendered || !output_path.exists() {
            let _ = fs::remove_file(&output_path);
            return None;
        }

        Some(output_path)
    }

    pub(crate) fn decode_svg_to_rgb_scaled(
        path: &PathBuf,
        max_px: (u32, u32),
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<(Vec<u8>, u32, u32)> {
        let png_path = Self::svg_to_temp_png(path, Some(cancel))?;
        Self::decode_image_to_rgb_scaled(&png_path, max_px)
    }

    /// Compute a centered, aspect-preserving cell rectangle for native image protocols.
    /// Uses a 1:2 cell aspect model (terminal cells are roughly twice as tall as wide).
    pub(crate) fn fit_native_image_area(area: Rect, img_w: u32, img_h: u32) -> Rect {
        if area.width == 0 || area.height == 0 || img_w == 0 || img_h == 0 {
            return area;
        }

        let avail_w = area.width as f32;
        let avail_h = (area.height as f32) * 2.0;
        let img_ratio = img_w as f32 / img_h as f32;
        let avail_ratio = avail_w / avail_h;

        let (fit_w, fit_h) = if img_ratio >= avail_ratio {
            let w = area.width;
            let h = (((w as f32 / img_ratio) / 2.0).floor() as u16)
                .max(1)
                .min(area.height);
            (w, h)
        } else {
            let h = area.height;
            let w = (((h as f32 * 2.0) * img_ratio).floor() as u16)
                .max(1)
                .min(area.width);
            (w, h)
        };

        let x = area.x + area.width.saturating_sub(fit_w) / 2;
        let y = area.y + area.height.saturating_sub(fit_h) / 2;
        Rect::new(x, y, fit_w, fit_h)
    }

    // -------------------------------------------------------------------------
    // Full-screen halfblock fallback preview
    // -------------------------------------------------------------------------

    /// Full-screen fallback preview that works on standard terminals by drawing
    /// true-color halfblocks (no native image protocol required).
    pub(crate) fn preview_images_with_halfblock_fullscreen(
        &mut self,
        start_path: PathBuf,
    ) -> io::Result<bool> {
        let images = self.slideshow_images();

        if images.is_empty() {
            return Ok(false);
        }

        let start_idx = images.iter().position(|p| *p == start_path).unwrap_or(0);

        let fallback_result = {
            let _tui = tui::suspend(ResumeMode::Cleared)?;
            Self::render_halfblock_fullscreen_slideshow(&images, start_idx)
        };

        Self::drain_pending_terminal_events();

        match fallback_result {
            Ok(idx) => {
                let selected = images[idx].clone();
                if let Some(name) = selected.file_name() {
                    self.select_active_entry_named(&name.to_string_lossy());
                }
                Ok(true)
            }
            Err(err_msg) => {
                self.set_status(format!("image preview failed: {}", err_msg));
                Ok(false)
            }
        }
    }

    fn render_halfblock_fullscreen_slideshow(
        images: &[PathBuf],
        start_idx: usize,
    ) -> Result<usize, ImageError> {
        if images.is_empty() {
            return Err(ImageError::NoImages);
        }

        enable_raw_mode()?;
        let run_result = (|| -> Result<usize, ImageError> {
            let mut idx = start_idx.min(images.len() - 1);

            loop {
                execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;

                let (tw, th) = crossterm::terminal::size()?;
                let image_rows = th.saturating_sub(1).max(1);
                let render_path = Self::renderable_image_path(&images[idx])?;

                if let Some((rgb, iw, ih)) =
                    Self::decode_image_to_rgb_scaled(&render_path, Self::MAX_IMAGE_PX)
                {
                    Self::draw_halfblock_terminal(&rgb, iw, ih, tw, image_rows)?;
                } else {
                    execute!(
                        io::stdout(),
                        MoveTo(0, 0),
                        ResetColor,
                        Print("[image could not be decoded]")
                    )?;
                }

                let help_row = th.saturating_sub(1);
                execute!(
                    io::stdout(),
                    MoveTo(0, help_row),
                    ResetColor,
                    Print(format!(
                        "[halfblock] {}/{}  [←/→ prev/next (exits at ends), q/Esc/Enter exit]",
                        idx + 1,
                        images.len()
                    ))
                )?;
                io::stdout().flush()?;

                let key = loop {
                    if event::poll(std::time::Duration::from_millis(120))?
                        && let Event::Key(k) = event::read()?
                    {
                        break k;
                    }
                };

                match key.code {
                    KeyCode::Left => {
                        if idx == 0 {
                            return Ok(idx);
                        }
                        idx -= 1;
                    }
                    KeyCode::Right => {
                        if idx + 1 >= images.len() {
                            return Ok(idx);
                        }
                        idx += 1;
                    }
                    KeyCode::Char('q') | KeyCode::Esc | KeyCode::Enter => return Ok(idx),
                    _ => {}
                }
            }
        })();

        let _ = disable_raw_mode();
        run_result
    }

    fn draw_halfblock_terminal(
        rgb_data: &[u8],
        img_w: u32,
        img_h: u32,
        display_w: u16,
        display_h: u16,
    ) -> io::Result<()> {
        if display_w == 0 || display_h == 0 || img_w == 0 || img_h == 0 || rgb_data.is_empty() {
            return Ok(());
        }

        let dw = display_w as u32;
        let dh = display_h as u32;
        let pixel_h = dh * 2;
        let scale = (dw as f32 / img_w as f32).min(pixel_h as f32 / img_h as f32);
        let render_w = ((img_w as f32 * scale) as u32).max(1).min(dw);
        let render_h = ((img_h as f32 * scale) as u32).max(1).min(pixel_h);
        let x_offset = (dw - render_w) / 2;
        let y_offset = (pixel_h - render_h) / 2;

        let mut out = io::stdout();
        for row in 0..dh {
            execute!(out, MoveTo(0, row as u16))?;
            let py_top = row * 2;
            let py_bot = row * 2 + 1;
            let top_in = py_top >= y_offset && py_top < y_offset + render_h;
            let bot_in = py_bot >= y_offset && py_bot < y_offset + render_h;

            for col in 0..dw {
                if !top_in && !bot_in || col < x_offset || col >= x_offset + render_w {
                    execute!(out, ResetColor, Print(" "))?;
                    continue;
                }

                let cell_x = col - x_offset;
                let fg = if top_in {
                    avg_pixel(
                        rgb_data,
                        img_w,
                        img_h,
                        render_w,
                        render_h,
                        cell_x,
                        py_top - y_offset,
                    )
                } else {
                    Color::Black
                };
                let bg = if bot_in {
                    avg_pixel(
                        rgb_data,
                        img_w,
                        img_h,
                        render_w,
                        render_h,
                        cell_x,
                        py_bot - y_offset,
                    )
                } else {
                    Color::Black
                };

                let fg = match fg {
                    Color::Rgb(r, g, b) => CtColor::Rgb { r, g, b },
                    _ => CtColor::Black,
                };
                let bg = match bg {
                    Color::Rgb(r, g, b) => CtColor::Rgb { r, g, b },
                    _ => CtColor::Black,
                };

                execute!(
                    out,
                    SetForegroundColor(fg),
                    SetBackgroundColor(bg),
                    Print("▀")
                )?;
            }
            execute!(out, ResetColor)?;
        }

        out.flush()
    }

    // -------------------------------------------------------------------------
    // Decode helpers (called from preview worker thread)
    // -------------------------------------------------------------------------

    /// Largest image kept in memory when the size it is shown at isn't known.
    pub(crate) const MAX_IMAGE_PX: (u32, u32) = (2048, 2048);

    /// Decode an image file to raw RGB bytes, scaled down to fit `max_px`.
    /// Returns `(rgb_bytes, width, height)` or `None` on decode failure.
    pub(crate) fn decode_image_to_rgb_scaled(
        path: &PathBuf,
        (max_w, max_h): (u32, u32),
    ) -> Option<(Vec<u8>, u32, u32)> {
        let reader = ImageReader::open(path).ok()?;
        let img = reader.decode().ok()?;
        let (w, h) = img.dimensions();

        let (new_w, new_h) = if w <= max_w && h <= max_h {
            (w, h)
        } else {
            let scale = (max_w as f32 / w.max(1) as f32).min(max_h as f32 / h.max(1) as f32);
            (
                ((w as f32 * scale) as u32).max(1),
                ((h as f32 * scale) as u32).max(1),
            )
        };

        let resized = if new_w == w && new_h == h {
            img.to_rgb8()
        } else {
            // Averages all pixels when scaling down, in half the time of
            // Lanczos3.
            img.resize(new_w, new_h, FilterType::Triangle).to_rgb8()
        };
        let (rw, rh) = (resized.width(), resized.height());
        Some((resized.into_raw(), rw, rh))
    }

    // -------------------------------------------------------------------------
    // Halfblock pane renderer (ratatui-native, works on all true-color terminals)
    // -------------------------------------------------------------------------

    /// Convert an RGB image buffer to ratatui `Line`s using "▀" half-block chars.
    /// Each character cell covers 2 pixel rows: top pixel = foreground color,
    /// bottom pixel = background color.  Output is `display_h` lines of `display_w`
    /// spans — fits directly inside a ratatui `Paragraph`.
    pub(crate) fn halfblock_lines(
        rgb_data: &[u8],
        img_w: u32,
        img_h: u32,
        display_w: u16,
        display_h: u16,
    ) -> Vec<Line<'static>> {
        if display_w == 0 || display_h == 0 || img_w == 0 || img_h == 0 || rgb_data.is_empty() {
            return Vec::new();
        }

        let dw = display_w as u32;
        let dh = display_h as u32;

        // Keep aspect ratio: compute the source region that fits inside display_w × (display_h*2)
        // without stretching.
        let pixel_h = dh * 2; // pixel rows we have to fill
        let scale_w = dw as f32 / img_w as f32;
        let scale_h = pixel_h as f32 / img_h as f32;
        let scale = scale_w.min(scale_h);
        let render_w = ((img_w as f32 * scale) as u32).max(1).min(dw);
        let render_h = ((img_h as f32 * scale) as u32).max(1).min(pixel_h);

        let x_offset = (dw - render_w) / 2;
        let y_offset = (pixel_h - render_h) / 2; // vertical centering offset (in pixel rows)

        let mut lines: Vec<Line<'static>> = Vec::with_capacity(dh as usize);

        for row in 0..dh {
            let py_top = row * 2;
            let py_bot = row * 2 + 1;

            // Check if both pixel rows are outside the rendered image region
            let top_in = py_top >= y_offset && py_top < y_offset + render_h;
            let bot_in = py_bot >= y_offset && py_bot < y_offset + render_h;

            if !top_in && !bot_in {
                // Entire row is padding — emit blank line
                lines.push(Line::from(vec![Span::raw(" ".repeat(dw as usize))]));
                continue;
            }

            let mut spans: Vec<Span<'static>> = Vec::with_capacity(dw as usize);

            for col in 0..dw {
                if col < x_offset || col >= x_offset + render_w {
                    spans.push(Span::raw(" "));
                    continue;
                }

                let cell_x = col - x_offset;

                let fg = if top_in {
                    avg_pixel(
                        rgb_data,
                        img_w,
                        img_h,
                        render_w,
                        render_h,
                        cell_x,
                        py_top - y_offset,
                    )
                } else {
                    Color::Black
                };
                let bg = if bot_in {
                    avg_pixel(
                        rgb_data,
                        img_w,
                        img_h,
                        render_w,
                        render_h,
                        cell_x,
                        py_bot - y_offset,
                    )
                } else {
                    Color::Black
                };

                spans.push(Span::styled("▀", Style::default().fg(fg).bg(bg)));
            }

            lines.push(Line::from(spans));
        }

        lines
    }

    // -------------------------------------------------------------------------
    // In-pane Kitty GP rendering helpers
    // -------------------------------------------------------------------------

    /// Encode raw RGB bytes to a PNG byte buffer (used for Kitty/iTerm2 pane emission).
    pub(crate) fn encode_rgb_to_png(rgb: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
        use image::{ImageFormat, RgbImage};
        let img = RgbImage::from_raw(w, h, rgb.to_vec())?;
        let dyn_img = image::DynamicImage::ImageRgb8(img);
        let mut buf = std::io::Cursor::new(Vec::new());
        dyn_img.write_to(&mut buf, ImageFormat::Png).ok()?;
        Some(buf.into_inner())
    }

    /// Delete a single Kitty Graphics Protocol image placement by its `image_id`,
    /// leaving any other concurrently-displayed Kitty images (e.g. the preview
    /// pane image vs. the help-screen logo) untouched.
    pub(crate) fn clear_kitty_pane_image(image_id: u32) -> io::Result<()> {
        let mut out = io::stdout();
        write!(out, "\x1b_Ga=d,d=i,i={},q=2\x1b\\", image_id)?;
        out.flush()
    }

    pub(crate) fn clear_preview_pane_area(pane: Rect) -> io::Result<()> {
        use crossterm::cursor::MoveTo;
        use crossterm::execute;

        let mut out = io::stdout();
        let blank = " ".repeat(pane.width as usize);
        for row in 0..pane.height {
            execute!(out, MoveTo(pane.x, pane.y + row), ResetColor)?;
            write!(out, "{}", blank)?;
        }
        out.flush()
    }

    pub(crate) fn emit_kitty_pane(
        png_data: &[u8],
        img_w: u32,
        img_h: u32,
        pane: Rect,
        image_id: u32,
    ) -> io::Result<()> {
        use crossterm::cursor::MoveTo;
        use crossterm::execute;
        let payload = BASE64_STANDARD.encode(png_data);
        let chunk_size = 4096;
        let bytes = payload.as_bytes();
        let mut out = io::stdout();
        execute!(out, MoveTo(pane.x, pane.y))?;
        let mut offset = 0;
        while offset < bytes.len() {
            let end = (offset + chunk_size).min(bytes.len());
            let chunk = &bytes[offset..end];
            let more = if end < bytes.len() { 1 } else { 0 };
            if offset == 0 {
                write!(
                    out,
                    "\x1b_Ga=T,f=100,i={},s={},v={},c={},r={},m={},q=2;{}\x1b\\",
                    image_id,
                    img_w,
                    img_h,
                    pane.width,
                    pane.height,
                    more,
                    std::str::from_utf8(chunk).unwrap_or("")
                )?;
            } else {
                write!(
                    out,
                    "\x1b_Gm={};{}\x1b\\",
                    more,
                    std::str::from_utf8(chunk).unwrap_or("")
                )?;
            }
            offset = end;
        }
        out.flush()
    }

    /// Pixel size of a terminal cell, if the terminal tells.
    fn known_cell_pixel_size() -> Option<(u32, u32)> {
        let ws = crossterm::terminal::window_size().ok()?;
        (ws.columns > 0 && ws.rows > 0 && ws.width > 0 && ws.height > 0).then(|| {
            (
                (ws.width as u32 / ws.columns as u32).max(1),
                (ws.height as u32 / ws.rows as u32).max(1),
            )
        })
    }

    /// Pixel size of a terminal cell, or a common one if the terminal doesn't tell.
    fn cell_pixel_size() -> (u32, u32) {
        Self::known_cell_pixel_size().unwrap_or((8, 16))
    }

    /// Pixels an image needs to look sharp in a pane of that many cells.
    pub(crate) fn pane_image_max_px(cols: u16, rows: u16) -> (u32, u32) {
        let (max_w, max_h) = Self::MAX_IMAGE_PX;
        match Self::known_cell_pixel_size() {
            Some((cell_w, cell_h)) => (
                (cols as u32 * cell_w).clamp(1, max_w),
                (rows as u32 * cell_h).clamp(1, max_h),
            ),
            None => (max_w, max_h),
        }
    }

    /// Widest the image can be, in columns, without getting taller than the
    /// pane; 0 if it is too tall even for one column.
    fn columns_fitting_height(
        (img_w, img_h): (u32, u32),
        pane: Rect,
        (cell_w, cell_h): (u32, u32),
    ) -> u16 {
        let pane_px_h = pane.height as u64 * cell_h as u64;
        let columns = pane_px_h * img_w as u64 / (img_h as u64 * cell_w as u64).max(1);
        columns.min(pane.width as u64) as u16
    }

    pub(crate) fn emit_iterm2_pane(
        png_data: &[u8],
        img_w: u32,
        img_h: u32,
        pane: Rect,
    ) -> io::Result<()> {
        use crossterm::cursor::MoveTo;
        use crossterm::execute;

        // Clear stale image from previous file before drawing the new one.
        Self::clear_preview_pane_area(pane)?;

        // WezTerm ignores the height when it is to preserve the aspect ratio,
        // and draws tall images over what is below the pane, where nothing
        // erases them: ask for a width that makes the height fit.
        let columns = Self::columns_fitting_height((img_w, img_h), pane, Self::cell_pixel_size());
        let preserve = u8::from(columns > 0);

        let payload = BASE64_STANDARD.encode(png_data);
        let mut out = io::stdout();
        execute!(out, MoveTo(pane.x, pane.y))?;
        write!(
            out,
            "\x1b]1337;File=inline=1;preserveAspectRatio={};width={};height={};doNotMoveCursor=1:{}\x07",
            preserve,
            columns.max(1),
            pane.height,
            payload
        )?;
        out.flush()
    }

    pub(crate) fn emit_sixel_pane(
        rgb_data: &[u8],
        img_w: u32,
        img_h: u32,
        pane: Rect,
    ) -> io::Result<()> {
        use crossterm::cursor::MoveTo;
        use crossterm::execute;
        use image::RgbImage;

        if rgb_data.is_empty() || img_w == 0 || img_h == 0 || pane.width == 0 || pane.height == 0 {
            return Ok(());
        }

        let Some(base_img) = RgbImage::from_raw(img_w, img_h, rgb_data.to_vec()) else {
            return Ok(());
        };

        // Resolve actual terminal pixel cell size from the OS.
        let (cell_px_w, cell_px_h) = Self::cell_pixel_size();

        // Clear the pane area so previous Sixel frames do not bleed through.
        Self::clear_preview_pane_area(pane)?;

        // Compute pixel budget for the full pane, then aspect-preserve resize into it.
        let max_w = (pane.width as u32) * cell_px_w;
        let max_h = (pane.height as u32) * cell_px_h;
        let resized = image::DynamicImage::ImageRgb8(base_img)
            .resize(max_w, max_h, FilterType::Lanczos3)
            .to_rgb8();

        let mut rgba: Vec<u8> =
            Vec::with_capacity((resized.width() as usize) * (resized.height() as usize) * 4);
        for px in resized.as_raw().as_chunks::<3>().0 {
            rgba.push(px[0]);
            rgba.push(px[1]);
            rgba.push(px[2]);
            rgba.push(255);
        }

        let image = icy_sixel::SixelImage::try_from_rgba(
            rgba,
            resized.width() as usize,
            resized.height() as usize,
        )
        .map_err(io::Error::other)?;
        let sixel_out = image.encode().map_err(io::Error::other)?;

        let mut out = io::stdout();
        execute!(out, MoveTo(pane.x, pane.y))?;
        out.write_all(sixel_out.as_bytes())?;
        out.flush()
    }

    // -------------------------------------------------------------------------
    // Full-screen native protocol preview (called on Enter key)
    // -------------------------------------------------------------------------

    /// Attempt native-protocol full-screen image preview. Leaves alternate screen,
    /// renders the image, waits for Enter, then returns to TUI.
    /// Returns `Ok(true)` when the image was shown; `Ok(false)` when the protocol
    /// is unsupported or the integration is disabled (caller falls back to viu/chafa).
    pub(crate) fn preview_images_with_native(&mut self, start_path: PathBuf) -> io::Result<bool> {
        let (protocol, _) = Self::terminal_image_protocol();
        if protocol == TerminalImageProtocol::Unsupported {
            return Ok(false);
        }
        if !self.integration_active("image-native") {
            return Ok(false);
        }

        let images = self.slideshow_images();

        if images.is_empty() {
            return Ok(false);
        }

        let start_idx = images.iter().position(|p| *p == start_path).unwrap_or(0);

        let native_result = {
            let _tui = tui::suspend(ResumeMode::Cleared)?;
            Self::render_native_fullscreen_slideshow(&images, start_idx, protocol)
        };

        Self::drain_pending_terminal_events();

        match native_result {
            Ok(idx) => {
                let selected = images[idx].clone();
                if let Some(name) = selected.file_name() {
                    self.select_active_entry_named(&name.to_string_lossy());
                }
                Ok(true)
            }
            Err(err_msg) => {
                self.set_status(format!("native image preview failed: {}", err_msg));
                Ok(false)
            }
        }
    }

    fn render_native_fullscreen_slideshow(
        images: &[PathBuf],
        start_idx: usize,
        protocol: TerminalImageProtocol,
    ) -> Result<usize, ImageError> {
        if images.is_empty() {
            return Err(ImageError::NoImages);
        }

        enable_raw_mode()?;
        let run_result = (|| -> Result<usize, ImageError> {
            let mut idx = start_idx.min(images.len() - 1);

            loop {
                execute!(io::stdout(), TermClear(ClearType::All), MoveTo(0, 0))?;
                let render_path = Self::renderable_image_path(&images[idx])?;
                Self::emit_native_image_protocol(&render_path, protocol, 2400)?;

                println!(
                    "\n  [{}]  {}/{}  [←/→ prev/next (exits at ends), q/Esc/Enter exit]",
                    protocol.label(),
                    idx + 1,
                    images.len()
                );
                io::stdout().flush()?;

                let key = loop {
                    if event::poll(std::time::Duration::from_millis(120))?
                        && let Event::Key(k) = event::read()?
                    {
                        break k;
                    }
                };

                match key.code {
                    KeyCode::Left => {
                        if idx == 0 {
                            return Ok(idx);
                        }
                        idx -= 1;
                    }
                    KeyCode::Right => {
                        if idx + 1 >= images.len() {
                            return Ok(idx);
                        }
                        idx += 1;
                    }
                    KeyCode::Char('q') | KeyCode::Esc | KeyCode::Enter => {
                        return Ok(idx);
                    }
                    _ => {}
                }
            }
        })();

        let _ = disable_raw_mode();
        run_result
    }

    /// Decode the image, scale it, and emit the protocol payload to stdout.
    pub(crate) fn emit_native_image_protocol(
        path: &PathBuf,
        protocol: TerminalImageProtocol,
        max_edge: u32,
    ) -> Result<(), ImageError> {
        match protocol {
            TerminalImageProtocol::Kitty => Self::emit_kitty(path, max_edge),
            TerminalImageProtocol::Iterm2Inline => Self::emit_iterm2(path, max_edge),
            TerminalImageProtocol::Sixel => Self::emit_sixel(path, max_edge),
            TerminalImageProtocol::Unsupported => Err(ImageError::UnsupportedProtocol),
        }
    }

    fn decode_to_png_bytes(
        path: &PathBuf,
        max_edge: u32,
    ) -> Result<(Vec<u8>, u32, u32), ImageError> {
        let reader = ImageReader::open(path)?;
        let mut img = reader.decode()?;
        let (w, h) = img.dimensions();
        if w > max_edge || h > max_edge {
            img = img.resize(max_edge, max_edge, FilterType::Triangle);
        }
        let (sw, sh) = img.dimensions();
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png)?;
        Ok((buf.into_inner(), sw, sh))
    }

    fn decode_to_rgb_bytes(
        path: &PathBuf,
        max_edge: u32,
    ) -> Result<(Vec<u8>, u32, u32), ImageError> {
        let reader = ImageReader::open(path)?;
        let mut img = reader.decode()?;
        let (w, h) = img.dimensions();
        if w > max_edge || h > max_edge {
            img = img.resize(max_edge, max_edge, FilterType::Triangle);
        }
        let rgb = img.to_rgb8();
        let (sw, sh) = (rgb.width(), rgb.height());
        Ok((rgb.into_raw(), sw, sh))
    }

    fn emit_kitty(path: &PathBuf, max_edge: u32) -> Result<(), ImageError> {
        let (png_data, w, h) = Self::decode_to_png_bytes(path, max_edge)?;
        let payload = BASE64_STANDARD.encode(&png_data);

        // Kitty graphics protocol: chunked transmission, f=100 (PNG), t=d (direct).
        // q=2 suppresses kitty's APC acknowledgment on every graphics command here
        // and below: crossterm has no APC parser and would deliver the response
        // bytes ("\x1b_Gi=1;OK\x1b\\") as stray keypresses (G, i, ...).
        let chunk_size = 4096;
        let bytes = payload.as_bytes();
        let mut out = io::stdout();
        let mut offset = 0;

        while offset < bytes.len() {
            let end = (offset + chunk_size).min(bytes.len());
            let chunk = &bytes[offset..end];
            let more = if end < bytes.len() { 1 } else { 0 };
            if offset == 0 {
                write!(
                    out,
                    "\x1b_Ga=T,f=100,s={},v={},m={},q=2;{}\x1b\\",
                    w,
                    h,
                    more,
                    std::str::from_utf8(chunk).unwrap_or("")
                )?;
            } else {
                write!(
                    out,
                    "\x1b_Gm={};{}\x1b\\",
                    more,
                    std::str::from_utf8(chunk).unwrap_or("")
                )?;
            }
            offset = end;
        }
        Ok(out.flush()?)
    }

    fn emit_iterm2(path: &PathBuf, max_edge: u32) -> Result<(), ImageError> {
        let (png_data, _, _) = Self::decode_to_png_bytes(path, max_edge)?;
        let payload = BASE64_STANDARD.encode(&png_data);
        let mut out = io::stdout();
        write!(
            out,
            "\x1b]1337;File=inline=1;preserveAspectRatio=1;width=auto;height=auto:{}\x07",
            payload
        )?;
        Ok(out.flush()?)
    }

    fn emit_sixel(path: &PathBuf, max_edge: u32) -> Result<(), ImageError> {
        let (rgb, w, h) = Self::decode_to_rgb_bytes(path, max_edge)?;

        let mut rgba: Vec<u8> = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for chunk in rgb.as_chunks::<3>().0 {
            rgba.push(chunk[0]);
            rgba.push(chunk[1]);
            rgba.push(chunk[2]);
            rgba.push(255);
        }

        let image = icy_sixel::SixelImage::try_from_rgba(rgba, w as usize, h as usize)
            .map_err(|e| ImageError::SixelImage(e.to_string()))?;
        let sixel_out = image
            .encode()
            .map_err(|e| ImageError::SixelEncode(e.to_string()))?;

        let mut out = io::stdout();
        out.write_all(sixel_out.as_bytes())?;
        Ok(out.flush()?)
    }

    pub(crate) fn preview_images_with_timg(&mut self, start_path: PathBuf) -> io::Result<()> {
        self.preview_images_with_tool(start_path, "timg", "timg -C --loops=1")
    }

    pub(crate) fn preview_images_with_chafa(&mut self, start_path: PathBuf) -> io::Result<()> {
        self.preview_images_with_tool(
            start_path,
            "chafa",
            "chafa --format symbols --colors none --polite on --relative off --optimize 0",
        )
    }

    pub(crate) fn preview_images_with_viu(&mut self, start_path: PathBuf) -> io::Result<()> {
        self.preview_images_with_tool(start_path, "viu", "viu -b")
    }

    /// Full-screen image slideshow over the current directory's images,
    /// navigated in a suspended-TUI bash loop. `viewer_invocation` is the
    /// trusted, hardcoded viewer command line (see the wrappers above); image
    /// paths are passed as positional arguments, never interpolated.
    fn preview_images_with_tool(
        &mut self,
        start_path: PathBuf,
        tool_tag: &str,
        viewer_invocation: &str,
    ) -> io::Result<()> {
        let images: Vec<PathBuf> = self
            .active_panel_state()
            .entries
            .iter()
            .map(|e| e.path())
            .filter(|p| Self::is_image_file(p))
            .collect();

        if images.is_empty() {
            return Ok(());
        }

        let mut idx = images.iter().position(|p| *p == start_path).unwrap_or(0);

        let result_file = match crate::util::tmp::private_file(&format!("sbrs_{tool_tag}_sel_"), "")
        {
            Ok(path) => path,
            Err(e) => {
                self.set_status(format!("failed to create temporary file: {e}"));
                return Ok(());
            }
        };

        let _tui = tui::suspend(ResumeMode::Plain)?;

        let script = r#"
idx="$1"
out_file="$2"
shift 2
paths=("$@")
count="${#paths[@]}"

if [[ "$count" -eq 0 ]]; then
  exit 1
fi

while true; do
  clear
    __VIEWER__ -- "${paths[$idx]}"

  # Viewers like timg query the terminal on startup (cell size CSI 16 t,
  # background color OSC 11, kitty graphics acks) and exit before the replies
  # arrive, so they land on our stdin. Drain them before showing the prompt
  # or they read as keypresses; once the prompt is visible, keys are live.
  while IFS= read -rsn1 -t 0.05 _; do :; done
  printf '\n[←/→ prev/next (exits at ends), q/Esc/Enter exit]\n'

  # Read keys without redrawing until one is actionable: redrawing on
  # unrecognized input would re-run the viewer, emitting fresh queries and
  # flooding stdin faster than one-key-per-redraw can drain it.
  while true; do
    IFS= read -rsn1 key || break 2
    if [[ "$key" == $'\x1b' ]]; then
      # Consume the whole escape-sequence tail; an empty tail is a lone Esc.
      seq=""
      while IFS= read -rsn1 -t 0.02 ch; do seq+="$ch"; done
      if [[ -z "$seq" ]]; then break 2; fi
      key+="$seq"
    fi

    case "$key" in
      $'\x1b[D')
        if (( idx == 0 )); then break 2; fi
        ((idx--))
        break
        ;;
      $'\x1b[C')
        if (( idx + 1 >= count )); then break 2; fi
        ((idx++))
        break
        ;;
      # read -n1 returns an empty key for Enter (the read delimiter).
      q|''|$'\n'|$'\r')
        break 2
        ;;
    esac
  done
done

printf '%s\n' "${paths[$idx]}" > "$out_file"
"#
        .replace("__VIEWER__", viewer_invocation);

        let mut cmd = Command::new("bash");
        cmd.arg("-lc")
            .arg(script)
            .arg("--")
            .arg(idx.to_string())
            .arg(result_file.to_string_lossy().to_string());
        for image in &images {
            cmd.arg(image);
        }
        let _ = crate::util::command::status_ignoring_sigint(&mut cmd);

        if let Ok(selected_path) = fs::read_to_string(&result_file) {
            let selected = selected_path.trim();
            if !selected.is_empty() {
                let selected_buf = PathBuf::from(selected);
                if let Some(pos) = images.iter().position(|p| *p == selected_buf) {
                    idx = pos;
                }
            }
        }
        let _ = fs::remove_file(&result_file);

        drop(_tui);
        Self::drain_pending_terminal_events();

        if let Some(name) = images[idx].file_name() {
            self.select_active_entry_named(&name.to_string_lossy());
        }

        Ok(())
    }

    pub(crate) fn drain_pending_terminal_events() {
        let mut drained = 0usize;
        while drained < 512 {
            match event::poll(Duration::from_millis(0)) {
                Ok(true) => {
                    if event::read().is_err() {
                        break;
                    }
                    drained += 1;
                }
                Ok(false) | Err(_) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_images_never_get_taller_than_the_pane() {
        let pane = Rect::new(27, 2, 52, 17);
        for cell in [(10, 22), (8, 16), (9, 15)] {
            for size in [(1024, 1024), (768, 1376), (1376, 768), (300, 2000)] {
                let columns = App::columns_fitting_height(size, pane, cell);
                assert!((1..=pane.width).contains(&columns));
                // The height a terminal derives from the width.
                let height = columns as u32 * cell.0 * size.1 / size.0;
                assert!(height <= pane.height as u32 * cell.1, "{size:?} {cell:?}");
            }
        }
        // Wide images still fill the pane, and absurdly tall ones don't fit.
        assert_eq!(
            App::columns_fitting_height((1000, 100), pane, (10, 22)),
            pane.width
        );
        assert_eq!(App::columns_fitting_height((1, 2000), pane, (10, 22)), 0);
    }
}

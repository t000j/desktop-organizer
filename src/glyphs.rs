use super::*;

impl Renderer {
    // 标题图标共用 16 DIP 的绘制网格，不依赖系统符号字体或外部图标包。
    pub(super) fn panel_mark(&self, p: &PanelConfig, c: Palette, locked: bool, hot: f32) {
        let (x, y) = (49, 24);
        let ink = if c.light { mix(c.ink, c.accent) } else { mix(0xF3F8FF, c.accent) };
        let tile = Rect::new(x - 13, y - 13, 26, 26);
        self.fill(tile, 8, c.accent, if c.light { 0.13 + 0.08 * hot } else { 0.22 + 0.09 * hot });
        self.outline(tile.inset(1), 7, ink, 0.09, 1.);
        let rect = |a, b, w, h| Rect::new(x + a, y + b, w, h);
        let stroke = |a, b, w, h, r| self.outline(rect(a, b, w, h), r, ink, 0.96, 1.45);
        let line = |a, b, u, v| self.line((x + a, y + b), (x + u, y + v), ink, 0.96, 1.55);
        let dot = |a, b, d| self.fill(rect(a, b, d, d), d / 2, ink, 0.98);
        if locked {
            stroke(-4, -7, 8, 9, 4);
            self.fill(rect(-6, -2, 12, 9), 3, ink, 1.);
            self.fill(rect(-1, 1, 2, 3), 1, if c.light { 0xFFFFFF } else { 0x17213A }, 1.);
            return;
        }
        match p.widget.as_deref() {
            None if p.real_folder.is_some() => {
                stroke(-7, -4, 14, 10, 2);
                line(-6, -6, -2, -6); line(-2, -6, 0, -4);
            }
            None => {
                stroke(-7, -6, 14, 12, 3);
                line(-7, 1, -3, 1); line(-3, 1, -1, 3); line(-1, 3, 1, 3); line(1, 3, 3, 1); line(3, 1, 7, 1);
            }
            Some("clock" | "recent") => {
                stroke(-7, -7, 14, 14, 7);
                line(0, -5, 0, 0); line(0, 0, 4, 2);
                if p.widget.as_deref() == Some("recent") { line(-8, -6, -8, -2); line(-8, -2, -4, -2); }
            }
            Some("calendar") => {
                stroke(-7, -5, 14, 12, 2); line(-7, -1, 7, -1);
                for dx in [-4, 4] { line(dx, -8, dx, -3); }
                dot(-4, 1, 3);
            }
            Some("music") => {
                dot(-7, 2, 5); dot(1, 0, 5);
                line(-3, 4, -3, -5); line(-3, -5, 5, -7); line(5, -7, 5, 2); line(-3, -2, 5, -4);
            }
            Some("weather") => {
                stroke(-5, -5, 10, 10, 5);
                for (a, b) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                    line(6 * a, 6 * b, 8 * a, 8 * b); dot(5 * (a + b) - 1, 5 * (b - a) - 1, 2);
                }
            }
            Some("photos" | "wallpaper") => {
                stroke(-7, -6, 14, 12, 3); dot(1, -4, 3);
                line(-7, 3, -3, -1); line(-3, -1, 1, 3); line(1, 3, 4, 0); line(4, 0, 7, 3);
            }
            Some("todo") => {
                stroke(-7, -7, 14, 14, 4); line(-4, 0, -1, 3); line(-1, 3, 4, -3);
            }
            Some("monitor" | "activity") => {
                for (dx, h) in [(-7, 6), (-3, 11), (1, 8), (5, 14)] { self.fill(rect(dx, 7 - h, 2, h), 1, ink, 0.96); }
            }
            Some("focus" | "countdown") => {
                stroke(-6, -5, 12, 12, 6); line(-3, -8, 3, -8); line(0, -8, 0, -5); line(0, 1, 3, -2);
            }
            Some("note" | "clipboard") => {
                stroke(-6, -7, 12, 14, 3); line(-3, -2, 3, -2); line(-3, 2, 1, 2);
                if p.widget.as_deref() == Some("clipboard") { self.fill(rect(-3, -8, 6, 3), 1, ink, 1.); }
            }
            _ => for a in [-7, 2] { for b in [-7, 2] { stroke(a, b, 5, 5, 2); } }
        }
    }

    pub(super) fn file_fallback(&self, icon: Rect, row: &Row, ink: u32, accent: u32) {
        let d = icon.w.min(icon.h);
        let (x, y) = (icon.x + d / 2, icon.y + d / 2);
        if row.is_dir {
            let folder = Rect::new(x - d * 9 / 20, y - d / 4, d * 9 / 10, d * 3 / 5);
            self.fill(Rect::new(folder.x, folder.y - d / 9, d * 2 / 5, d / 4), d / 12, 0xD99532, 1.);
            self.fill(folder, d / 10, 0xF3BB50, 1.);
            self.fill(folder.inset(2), d / 11, 0xFFE4A3, 0.63);
            return;
        }
        let (tone, label) = match row.extension.as_str() {
            "doc" | "docx" | "rtf" => (0x3569D6, "W"),
            "csv" | "xls" | "xlsx" => (0x178763, "X"),
            "ppt" | "pptx" => (0xC15D32, "P"),
            "pdf" => (0xCD4147, "PDF"),
            "zip" | "rar" | "7z" => (0x8955BD, "ZIP"),
            _ => (accent, ""),
        };
        let page = Rect::new(x - d / 3, icon.y + 2, d * 2 / 3, d - 4);
        self.fill(page, d / 10, 0xF7FAFF, 0.96);
        self.outline(page, d / 10, ink, 0.18, 1.);
        self.line((x - d / 5, y - d / 5), (x + d / 5, y - d / 5), tone, 0.46, 1.4);
        let band = Rect::new(x - d * 2 / 5, y - d / 12, d * 4 / 5, d * 2 / 5);
        self.fill(band, d / 12, tone, 1.);
        let ext = if label.is_empty() { row.extension.chars().take(3).collect::<String>().to_uppercase() } else { label.into() };
        let color = Palette::on_color(tone);
        self.text("Segoe UI", &ext, band, (d / 4).clamp(7, 14), true, true, color, 1.);
    }
}

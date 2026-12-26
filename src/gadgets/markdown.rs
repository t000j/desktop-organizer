//! 便签的受限 Markdown 排版。输入始终按纯文本处理，不执行 HTML 或请求远程资源。
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Block { #[default] Text, Title, Subtitle, Quote, Code, Divider }

#[derive(Default)]
pub struct Line {
    pub block: Block,
    pub text: Vec<u16>,
    pub runs: Vec<(char, u32, u32)>,
}

impl Line {
    pub fn size(&self) -> i32 {
        match self.block { Block::Title => 18, Block::Subtitle => 16, Block::Code => 13, _ => 14 }
    }

    fn push(&mut self, c: char, style: char) {
        let start = self.text.len() as u32;
        self.text.extend_from_slice(c.encode_utf16(&mut [0u16; 2]));
        if style == ' ' { return; }
        let len = self.text.len() as u32 - start;
        if let Some((mark, from, count)) = self.runs.last_mut() {
            if *mark == style && *from + *count == start { *count += len; return; }
        }
        self.runs.push((style, start, len));
    }
}

pub fn lines(text: &str, width: i32) -> Vec<Line> {
    let mut output = vec![];
    let mut code = false;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") { code = !code; continue; }
        let (block, content) = if code { (Block::Code, raw.to_owned()) }
            else if matches!(trimmed, "---" | "***" | "___") { (Block::Divider, String::new()) }
            else if let Some(title) = trimmed.strip_prefix("# ") { (Block::Title, title.into()) }
            else if trimmed.starts_with("##") { (Block::Subtitle, trimmed.trim_start_matches('#').trim().into()) }
            else if let Some(quote) = trimmed.strip_prefix('>') { (Block::Quote, quote.trim_start().into()) }
            else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
                let mut line = format!("•  {item}");
                for (tag, prefix) in [("[ ] ", "□"), ("[x] ", "✓"), ("[X] ", "✓")] {
                    if let Some(task) = item.strip_prefix(tag) { line = format!("{prefix}  {task}"); }
                }
                (Block::Text, line)
            } else { (Block::Text, raw.into()) };
        let mut line = Line { block, ..Default::default() };
        let mut remaining = content.as_str();
        let (mut used, mut closing) = (0, "");
        let mut style = ' ';
        while !remaining.is_empty() {
            if !code {
                if !closing.is_empty() && remaining.starts_with(closing) {
                    remaining = &remaining[closing.len()..];
                    closing = "";
                    style = ' ';
                    continue;
                }
                if closing.is_empty() {
                    if let Some((tag, format)) = [("**", 'b'), ("__", 'b'), ("~~", 's'), ("`", 'c'), ("*", 'i')]
                        .into_iter().find(|(tag, _)| remaining.strip_prefix(*tag).is_some_and(|s| s.contains(*tag))) {
                        closing = tag;
                        style = format;
                        remaining = &remaining[tag.len()..];
                        continue;
                    }
                }
            }
            let Some(c) = remaining.chars().next() else { break };
            remaining = &remaining[c.len_utf8()..];
            let step = if c.is_ascii() && !c.is_ascii_uppercase() { line.size() * 3 / 5 } else { line.size() };
            if used + step > (width - 32).max(32) && !line.text.is_empty() {
                output.push(line);
                line = Line { block, ..Default::default() };
                used = 0;
            }
            line.push(c, style);
            used += step;
        }
        output.push(line);
    }
    output
}

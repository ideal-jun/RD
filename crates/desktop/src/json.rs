//! Display JSON without rewriting numbers, escaping strings or sorting object keys.
use crate::palette;
use desk_core::i18n::tr;
use desk_core::tf;
use gpui_kit::{
    Context, HighlightStyle, SharedString, Window,
    component::input::{
        EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
    },
};
use std::ops::Range;

pub struct Presentation {
    source: String,
    pub pretty: String,
}
impl Presentation {
    pub fn new(source: String) -> anyhow::Result<Self> {
        serde_json::from_str::<serde_json::Value>(&source)?;
        let mut pretty = String::new();
        let mut depth = 0;
        let mut previous = "";
        for (range, _) in tokens(&source) {
            let token = &source[range];
            let closing = matches!(token, "}" | "]");
            let opened = matches!(previous, "[" | "{");
            if closing {
                depth -= 1;
            }
            if (opened && !closing) || (closing && !opened) || previous == "," {
                pretty.push('\n');
                pretty.push_str(&"  ".repeat(depth));
            } else if previous == ":" {
                pretty.push(' ');
            }
            pretty.push_str(token);
            if matches!(token, "[" | "{") {
                depth += 1;
            }
            anyhow::ensure!(
                pretty.len() <= 4 * 1024 * 1024,
                tr("JSON 展开后超过 4 MiB，请使用原文视图")
            );
            previous = token;
        }
        Ok(Self { source, pretty })
    }
    pub fn apply_format(mut self) -> Self {
        self.source.clone_from(&self.pretty);
        self
    }
    pub fn value(&self, edited: &str) -> String {
        if edited == self.pretty {
            self.source.clone()
        } else {
            edited.into()
        }
    }
}

// Scan byte offsets of ASCII delimiters only. Partial tokens are valid while typing.
pub(super) fn tokens(s: &str) -> impl Iterator<Item = (Range<usize>, u32)> + '_ {
    let b = s.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        let first = *b.get(i)?;
        i += 1;
        let color = match first {
            b'"' => {
                while i < b.len() {
                    let ch = b[i];
                    i += 1;
                    if ch == b'"' {
                        break;
                    }
                    if ch == b'\\' && i < b.len() {
                        i += 1;
                    }
                }
                if s[i..].trim_start().starts_with(':') {
                    0x91c2ff
                } else {
                    0x83dbaf
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' => 0xaab3c7,
            _ => {
                while i < b.len() && !b[i].is_ascii_whitespace() && !b"{}[]:,\"".contains(&b[i]) {
                    i += 1;
                }
                if first == b'-' || first.is_ascii_digit() {
                    0xffbd83
                } else {
                    0xcaa8fa
                }
            }
        };
        Some((start..i, color))
    })
}

#[derive(Default)]
pub struct Colors(Vec<(Range<usize>, u32)>);
impl InputHighlighter for Colors {
    fn language(&self) -> SharedString {
        "json".into()
    }
    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.0.clear();
        if text.len() <= 1024 * 1024 {
            self.0.extend(tokens(&text.to_string()));
        }
    }
    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut result = vec![];
        let mut at = range.start;
        let start = self.0.partition_point(|(token, _)| token.end <= at);
        for (token, color) in &self.0[start..] {
            if token.start >= range.end {
                break;
            }
            if at < token.start {
                result.push((at..token.start, HighlightStyle::default()));
            }
            at = token.end.min(range.end);
            result.push((
                token.start.max(range.start)..at,
                HighlightStyle {
                    color: Some(palette::rgb(*color).into()),
                    ..Default::default()
                },
            ));
        }
        if at < range.end {
            result.push((at..range.end, HighlightStyle::default()));
        }
        result
    }
    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        if text.len() > 1024 * 1024 {
            return vec![];
        }
        folds(&text.to_string())
    }
}

// Match delimiters, not indentation. Delimiters inside escaped strings are tokens of their own.
fn folds(text: &str) -> Vec<FoldRange> {
    let (mut pos, mut line) = (0, 0);
    let mut stack = Vec::new();
    let mut ranges = Vec::new();
    for (span, _) in tokens(text) {
        line += text.as_bytes()[pos..span.start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        pos = span.start;
        match &text[span] {
            "{" => stack.push(("}", line)),
            "[" => stack.push(("]", line)),
            end @ ("}" | "]") => {
                if let Some((expected, start)) = stack.pop()
                    && expected == end
                    && line > start
                {
                    ranges.push(FoldRange::new(start, line));
                }
            }
            _ => {}
        }
    }
    ranges.sort_unstable_by_key(|r| (r.start_line, std::cmp::Reverse(r.end_line)));
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}
pub fn validate(text: &str) -> Result<(), String> {
    serde_json::from_str::<serde_json::Value>(text)
        .map(|_| ())
        .map_err(|e| {
            let why = e.to_string();
            let detail = why.split(" at line ").next().unwrap_or(&why);
            let reason = match detail {
                "trailing comma" => tr("移除结尾多余的逗号"),
                "key must be a string" => tr("字段名需要用双引号包裹"),
                "expected value" => tr("缺少有效值"),
                "expected `:`" => tr("字段名后缺少冒号"),
                "expected `,` or `}`" => tr("需要逗号或右花括号"),
                "expected `,` or `]`" => tr("需要逗号或右方括号"),
                "trailing characters" => tr("末尾有多余内容"),
                "invalid escape" => tr("转义字符无效"),
                "invalid number" => tr("数字格式无效"),
                "EOF while parsing a string" => tr("字符串缺少结束引号"),
                "EOF while parsing an object" => tr("对象缺少右花括号"),
                "EOF while parsing a list" => tr("数组缺少右方括号"),
                "EOF while parsing a value" => tr("请补全 JSON 值"),
                _ => detail,
            };
            // serde_json reports byte columns. Count Unicode characters for the editor.
            let row = e.line().max(1);
            let line = text.split('\n').nth(row - 1).unwrap_or_default();
            let offset = if e.is_eof() {
                line.len()
            } else {
                e.column().saturating_sub(1)
            };
            let col = 1 + line.char_indices().take_while(|(i, _)| *i < offset).count();
            tf!(
                "JSON 第 {row} 行，第 {col} 列 · {reason}",
                "JSON line {row}, column {col} · {reason}"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{Presentation, tokens};
    #[test]
    fn folding_ignores_strings_and_validation_locates_errors() {
        use super::{FoldRange, folds, validate};
        let json = r#"{
  "a": [
    "} [",
    {}
  ]
}"#;
        assert_eq!(folds(json), [FoldRange::new(0, 5), FoldRange::new(1, 4)]);
        assert!(validate(json).is_ok());
        assert!(validate("{\n  :5}").unwrap_err().contains("第 2 行"));
        assert_eq!(folds("{\n[\n]").len(), 1);
        let broken = r#"{"status":"已发货",}"#;
        assert_eq!(
            validate(broken).unwrap_err(),
            format!(
                "JSON 第 1 行，第 {} 列 · 移除结尾多余的逗号",
                broken.chars().count()
            )
        );
    }
    #[test]
    fn preserve_original_and_escaped_json() {
        let original = r#"{"z":"中文\"\\","a":[1.2300,{},true],"a":null}"#;
        let view = Presentation::new(original.into()).unwrap();
        assert!(view.pretty.contains("1.2300"));
        assert_eq!(view.value(&view.pretty), original);
        assert_eq!(view.value("[]"), "[]");
        assert_eq!(
            tokens(&view.pretty)
                .map(|(r, _)| &view.pretty[r])
                .collect::<String>(),
            original
        );
        assert!(Presentation::new("{".into()).is_err());
        assert_eq!(tokens("未完成 \"测试\\").count(), 2);
    }
}

//! Interactive rendering only. Keep raw responses for scripts and data operations.
use redis::Value;
use std::fmt::Write;

pub(super) fn render(value: &Value) -> String {
    let mut out = String::new();
    append(&mut out, value, 0);
    out
}

fn append(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::Int(n) => {
            let _ = write!(out, "(integer) {n}");
        }
        Value::BulkString(data) => {
            out.push('"');
            for chunk in data.utf8_chunks() {
                for ch in chunk.valid().chars() {
                    if out.len() > 1024 * 1024 {
                        return;
                    }
                    match ch {
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        '\\' | '"' => {
                            out.push('\\');
                            out.push(ch);
                        }
                        c if c.is_ascii_control() => {
                            let _ = write!(out, "\\x{:02x}", c as u8);
                        }
                        _ => out.push(ch),
                    }
                }
                for byte in chunk.invalid() {
                    let _ = write!(out, "\\x{byte:02x}");
                }
                if out.len() > 1024 * 1024 {
                    break;
                }
            }
            out.push('"');
        }
        Value::Array(items) | Value::Set(items) => {
            if items.is_empty() {
                out.push_str("(empty array)");
                return;
            }
            let width = items.len().to_string().len();
            for (i, entry) in items.iter().enumerate() {
                if out.len() > 1024 * 1024 {
                    break;
                }
                if i > 0 {
                    let _ = write!(out, "\n{:indent$}", "");
                }
                let _ = write!(out, "{:width$}) ", i + 1);
                append(out, entry, indent + width + 2);
            }
        }
        _ => out.push_str(&super::display(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_arrays_and_bytes() {
        let value = Value::Array(vec![
            Value::Int(2),
            Value::Array(vec![
                Value::BulkString("你好".as_bytes().to_vec()),
                Value::Nil,
                Value::BulkString(vec![0, 255, b'\n', b'"', b'\\']),
            ]),
        ]);
        assert_eq!(
            render(&value),
            r#"1) (integer) 2
2) 1) "你好"
   2) (nil)
   3) "\x00\xff\n\"\\""#
        );
        assert_eq!(render(&Value::Array(vec![])), "(empty array)");
        assert_eq!(render(&Value::Okay), "OK");
    }
}

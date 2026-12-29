//! Unicode 字元序列的逐字對照。原文字串保留在主要閱讀區。
//! 本區連標點與空白都列出，不用這份對照取代批次報告的整句判定。
use super::e;

#[derive(Debug, PartialEq)]
struct Block {
    a: std::ops::Range<usize>,
    b: std::ops::Range<usize>,
}

fn differences(a: &[char], b: &[char]) -> Vec<Block> {
    if a == b {
        return vec![];
    }
    // Six short, fixed teaching clips. For an unexpected large input, keep
    // the two full strings and group their middle difference in bounded space.
    if a.len().saturating_mul(b.len()) > 262_144 || a.is_empty() || b.is_empty() {
        let first = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let last = a[first..]
            .iter()
            .rev()
            .zip(b[first..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        return vec![Block {
            a: first..a.len() - last,
            b: first..b.len() - last,
        }];
    }
    let stride = b.len() + 1;
    let mut lengths = vec![0usize; (a.len() + 1) * stride];
    for x in (0..a.len()).rev() {
        for y in (0..b.len()).rev() {
            let p = x * stride + y;
            lengths[p] = if a[x] == b[y] {
                1 + lengths[p + stride + 1]
            } else {
                lengths[p + stride].max(lengths[p + 1])
            };
        }
    }
    let (mut x, mut y) = (0, 0);
    let mut blocks = Vec::new();
    while x < a.len() || y < b.len() {
        if x < a.len() && y < b.len() && a[x] == b[y] {
            x += 1;
            y += 1;
            continue;
        }
        let (left, right) = (x, y);
        while x < a.len() || y < b.len() {
            if x < a.len() && y < b.len() && a[x] == b[y] {
                break;
            }
            let p = x * stride + y;
            if y == b.len() || (x < a.len() && lengths[p + stride] >= lengths[p + 1]) {
                x += 1;
            } else {
                y += 1;
            }
        }
        blocks.push(Block {
            a: left..x,
            b: right..y,
        });
    }
    blocks
}

fn side(label: &str, text: &[char], range: std::ops::Range<usize>) -> String {
    let pos = if range.is_empty() {
        if range.start == 0 {
            "句首".into()
        } else if range.start == text.len() {
            "句尾".into()
        } else {
            format!("第 {} 字後", range.start)
        }
    } else if range.len() == 1 {
        format!("第 {} 字", range.start + 1)
    } else {
        format!("第 {}–{} 字", range.start + 1, range.end)
    };
    let content = if range.is_empty() {
        String::from(r#"<span class="al-absence">無對應文字</span>"#)
    } else {
        let mut value = String::new();
        for c in &text[range] {
            match *c {
                '\r' | '\n' => value.push_str("〔換行〕"),
                c if c.is_whitespace() => value.push_str("〔空白〕"),
                c => value.push(c),
            }
        }
        format!("<mark>{}</mark>", e(&value))
    };
    format!(r#"<div><span class="al-label">{label} · {pos}</span>{content}</div>"#)
}

pub(super) fn view(reference: &str, text: &str) -> String {
    let a: Vec<_> = reference.chars().collect();
    let b: Vec<_> = text.chars().collect();
    let blocks = differences(&a, &b);
    if blocks.is_empty() {
        return String::from(
            r#"<p class="al-caption" data-audio-diff>逐字對照未見差異，含空白與標點。</p>"#,
        );
    }
    let mut html = format!(
        r#"<details class="al-expand al-diff" data-audio-diff><summary>逐字對照 · {} 處差異</summary>
<p class="al-caption">依原始字序列出相鄰差異，包含空白與句讀。「無對應文字」表示這一側沒有相同位置的片段。</p><ol>"#,
        blocks.len()
    );
    for block in blocks {
        html.push_str(&format!(
            r#"<li class="al-pair">{}{}</li>"#,
            side("腳本", &a, block.a),
            side("轉寫", &b, block.b)
        ));
    }
    html.push_str("</ol></details>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn respects_chinese_positions_and_empty_regions() {
        assert!(view("右胸痛。", "左胸痛。").contains("腳本 · 第 1 字"));
        assert!(view("450 mL", "4500 mL").contains("無對應文字"));
        assert!(view("甲，乙", "甲乙").contains("<mark>，</mark>"));
        assert!(view("中文", "中文").contains("未見差異"));
        assert!(view("病人喝水", "").contains("無對應文字"));
        assert!(view("病人<甲>", "病人乙").contains("&lt;甲&gt;"));
    }
    #[test]
    fn multiple_edits_preserve_all_equal_gaps() {
        let a: Vec<_> = "A病人說6毫升。".chars().collect();
        let b: Vec<_> = "病人說60毫升！".chars().collect();
        let spans = differences(&a, &b);
        assert_eq!(spans.len(), 3);
        let (mut i, mut j) = (0, 0);
        for z in spans {
            assert_eq!(a[i..z.a.start], b[j..z.b.start]);
            (i, j) = (z.a.end, z.b.end);
        }
        assert_eq!(a[i..], b[j..]);
    }
}

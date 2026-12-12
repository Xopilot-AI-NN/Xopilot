//! Ограниченный просмотр строк и консервативное трёхстороннее слияние.
use std::ops::Range;

const MAX_LINES: usize = 8192;
const MAX_PREVIEW: usize = 12 * 1024;

fn lines(text: &str) -> Option<Vec<&str>> {
    let rows: Vec<_> = text
        .split_inclusive('\n')
        .take(MAX_LINES + 1)
        .collect();
    (rows.len() <= MAX_LINES).then_some(rows)
}

fn changed(
    before: &[&str],
    after: &[&str],
) -> (Range<usize>, Range<usize>) {
    let start = before
        .iter()
        .zip(after)
        .take_while(|(a, b)| a == b)
        .count();
    let end = before[start..]
        .iter()
        .rev()
        .zip(after[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (start..before.len() - end, start..after.len() - end)
}

/// Одно непрерывное изменение на сторону; сложные или совпадающие позиции не угадываем.
pub(super) fn merge(
    base: &str,
    disk: &str,
    draft: &str,
) -> Option<String> {
    if base == disk || disk == draft {
        return Some(draft.to_owned());
    }
    if base == draft {
        return Some(disk.to_owned());
    }
    let base = lines(base)?;
    let disk = lines(disk)?;
    let draft = lines(draft)?;
    let (a, disk_edit) = changed(&base, &disk);
    let (b, draft_edit) = changed(&base, &draft);
    let (first, second) =
        if a.end <= b.start && a.start != b.start {
            ((a, &disk[disk_edit]), (b, &draft[draft_edit]))
        } else if b.end <= a.start && a.start != b.start {
            ((b, &draft[draft_edit]), (a, &disk[disk_edit]))
        } else {
            return None;
        };
    let ((a, x), (b, y)) = (first, second);
    let result: String = base[..a.start]
        .iter()
        .chain(x)
        .chain(&base[a.end..b.start])
        .chain(y)
        .chain(&base[b.end..])
        .copied()
        .collect();
    (result.len() <= 1024 * 1024).then_some(result)
}

fn row(out: &mut String, marker: char, text: &str) -> bool {
    if out.len() + 16 >= MAX_PREVIEW {
        return false;
    }
    out.push(marker);
    out.push(' ');
    let room = (MAX_PREVIEW - out.len() - 8).min(2048);
    let part = &text[..text.floor_char_boundary(room)];
    out.push_str(part);
    if part.len() < text.len() {
        out.push('…');
    }
    if !part.ends_with('\n') {
        out.push('\n');
    }
    true
}

pub(super) fn diff(on_disk: &str, draft: &str) -> String {
    if on_disk == draft {
        return "Текст на диске и черновик совпадают."
            .into();
    }
    let Some(left) = lines(on_disk) else {
        return "Версия на диске слишком велика для сравнения строк.".into();
    };
    let Some(right) = lines(draft) else {
        return "Черновик слишком велик для сравнения строк.".into();
    };
    let (a, b) = changed(&left, &right);
    let mut out = format!(
        "@@ Строка {}: − диск, + черновик @@\n",
        a.start + 1
    );
    let old = &left[a];
    let new = &right[b];
    if old.len() <= 256 && new.len() <= 256 {
        let width = new.len() + 1;
        let mut common =
            vec![0u16; (old.len() + 1) * width];
        for (i, before) in old.iter().enumerate().rev() {
            for (j, after) in new.iter().enumerate().rev() {
                let at = i * width + j;
                common[at] = if before == after {
                    1 + common[at + width + 1]
                } else {
                    common[at + width].max(common[at + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < new.len() {
            let added = if i < old.len()
                && j < new.len()
                && old[i] == new[j]
            {
                i += 1;
                j += 1;
                row(&mut out, ' ', old[i - 1])
            } else if j == new.len()
                || (i < old.len()
                    && common[(i + 1) * width + j]
                        >= common[i * width + j + 1])
            {
                i += 1;
                row(&mut out, '−', old[i - 1])
            } else {
                j += 1;
                row(&mut out, '+', new[j - 1])
            };
            if !added {
                out.push_str("… сравнение усечено");
                break;
            }
        }
    } else {
        for (marker, rows) in [('−', old), ('+', new)] {
            if !rows
                .iter()
                .all(|text| row(&mut out, marker, text))
            {
                out.push_str("… сравнение усечено");
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_non_overlapping_changes_and_refuses_overlaps()
     {
        let base = "a\nb\nc\nd\n";
        assert_eq!(
            merge(base, "A\nb\nc\nd\n", "a\nb\nc\nD\n")
                .as_deref(),
            Some("A\nb\nc\nD\n")
        );
        assert_eq!(
            merge(base, "X\nb\nc\nd\n", "Y\nb\nc\nd\n"),
            None
        );
        assert_eq!(
            merge(
                base,
                "X\na\nb\nc\nd\n",
                "Y\na\nb\nc\nd\n"
            ),
            None
        );
        assert_eq!(
            merge(base, "a\nc\nd\n", "a\nb\nc\nd\nend")
                .as_deref(),
            Some("a\nc\nd\nend")
        );
    }

    #[test]
    fn diff_keeps_common_middle_and_bounds_utf8_output() {
        let shown = diff("a\nsame\nb\n", "x\nsame\ny\n");
        assert!(
            shown.contains("− a\n+ x\n  same\n− b\n+ y\n")
        );
        assert!(
            diff("base", &"🐱".repeat(4096)).len()
                <= MAX_PREVIEW
        );
    }
}

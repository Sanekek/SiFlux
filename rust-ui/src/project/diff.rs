//! Line diffs for the comparison view and unified patches of library edits.
const CONTEXT: usize = 3;
/// Beyond this many changed lines a file is shown as one replacement.
const MAX_EDITS: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Keep,
    Delete,
    Insert,
}

/// Myers' O(ND) shortest edit script, or None when it needs more than `limit` edits.
fn myers(a: &[&str], b: &[&str], limit: usize) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m) as usize;
    let off = max as isize + 1;
    let mut v = vec![0isize; 2 * max + 3];
    // trace[d] holds v[-d-1..=d+1] as it was before step d.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let at = |row: &[isize], d: isize, k: isize| row[(k + d + 1) as usize];
    for d in 0..=max.min(limit) as isize {
        trace.push(v[(off - d - 1) as usize..=(off + d + 1) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let i = (off + k) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) { v[i + 1] } else { v[i - 1] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x >= n && y >= m {
                let mut ops = Vec::new();
                let (mut x, mut y) = (n, m);
                for d in (0..trace.len() as isize).rev() {
                    let row = &trace[d as usize];
                    let k = x - y;
                    let prev_k =
                        if k == -d || (k != d && at(row, d, k - 1) < at(row, d, k + 1)) { k + 1 } else { k - 1 };
                    let prev_x = if d == 0 { 0 } else { at(row, d, prev_k) };
                    let prev_y = if d == 0 { 0 } else { prev_x - prev_k };
                    while x > prev_x && y > prev_y {
                        ops.push(Op::Keep);
                        x -= 1;
                        y -= 1;
                    }
                    if d > 0 {
                        ops.push(if x == prev_x { Op::Insert } else { Op::Delete });
                    }
                    (x, y) = (prev_x, prev_y);
                }
                ops.reverse();
                return Some(ops);
            }
            k += 2;
        }
    }
    None
}

fn script(a: &[&str], b: &[&str]) -> Vec<Op> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (mid_a, mid_b) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let middle = myers(mid_a, mid_b, MAX_EDITS).unwrap_or_else(|| {
        std::iter::repeat_n(Op::Delete, mid_a.len()).chain(std::iter::repeat_n(Op::Insert, mid_b.len())).collect()
    });
    let mut ops = vec![Op::Keep; prefix];
    ops.extend(middle);
    ops.extend(std::iter::repeat_n(Op::Keep, suffix));
    ops
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Same,
    Removed,
    Added,
}

/// How many lines changed. One that was replaced counts once.
pub fn changed(lines: &[Line]) -> usize {
    let blocks = lines.split(|line| line.side == Side::Same).map(counts);
    blocks.map(|(added, removed)| added.max(removed)).sum()
}

/// One displayed line. Numbers count from 1. `text` excludes the line ending.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Line<'a> {
    pub side: Side,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: &'a str,
    /// False for a last line without a trailing newline.
    pub eol: bool,
}

/// Every line of both texts in display order, unchanged lines included.
pub fn lines<'a>(old: &'a str, new: &'a str) -> Vec<Line<'a>> {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let split = |raw: &'a str| match raw.strip_suffix('\n') {
        Some(body) => (body.strip_suffix('\r').unwrap_or(body), true),
        None => (raw, false),
    };
    let (mut i, mut j) = (0, 0);
    script(&a, &b)
        .into_iter()
        .map(|op| {
            let line = match op {
                Op::Keep => {
                    let (text, eol) = split(b[j]);
                    Line { side: Side::Same, old: Some(i + 1), new: Some(j + 1), text, eol }
                }
                Op::Delete => {
                    let (text, eol) = split(a[i]);
                    Line { side: Side::Removed, old: Some(i + 1), new: None, text, eol }
                }
                Op::Insert => {
                    let (text, eol) = split(b[j]);
                    Line { side: Side::Added, old: None, new: Some(j + 1), text, eol }
                }
            };
            match op {
                Op::Keep => (i, j) = (i + 1, j + 1),
                Op::Delete => i += 1,
                Op::Insert => j += 1,
            }
            line
        })
        .collect()
}

/// Ranges of `lines` to show: each change with `context` lines around it, nearby changes merged.
pub fn hunks(lines: &[Line], context: usize) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        if line.side == Side::Same {
            continue;
        }
        let start = n.saturating_sub(context);
        let end = (n + 1 + context).min(lines.len());
        match out.last_mut() {
            Some(last) if start <= last.end => last.end = last.end.max(end),
            _ => out.push(start..end),
        }
    }
    out
}

/// Added and removed line counts.
pub fn counts(lines: &[Line]) -> (usize, usize) {
    let added = lines.iter().filter(|l| l.side == Side::Added).count();
    let removed = lines.iter().filter(|l| l.side == Side::Removed).count();
    (added, removed)
}

/// The changed lines with some lines around them, to read in the app. Gaps show as `…`.
pub fn changes(lines: &[Line]) -> String {
    let mut out = String::new();
    for (n, hunk) in hunks(lines, CONTEXT).into_iter().enumerate() {
        if n > 0 {
            out.push_str("…\n");
        }
        for line in &lines[hunk] {
            out.push_str(match line.side {
                Side::Same => "  ",
                Side::Removed => "- ",
                Side::Added => "+ ",
            });
            out.push_str(line.text);
            out.push('\n');
        }
    }
    out
}

/// Unified diff of `old` and `new` with `---`/`+++` headers, or empty when they match.
pub fn unified(old: &str, new: &str, from: &str, to: &str) -> String {
    if old == new {
        return String::new();
    }
    let lines = lines(old, new);
    let mut out = format!("--- {from}\n+++ {to}\n");
    for hunk in hunks(&lines, CONTEXT) {
        let before = &lines[..hunk.start];
        let shown = &lines[hunk];
        // An empty side starts at the line before the hunk.
        let range = |numbers: Vec<usize>, before: usize| match numbers.first() {
            Some(first) => format!("{first},{}", numbers.len()),
            None => format!("{before},0"),
        };
        let old =
            range(shown.iter().filter_map(|l| l.old).collect(), before.iter().filter(|l| l.old.is_some()).count());
        let new =
            range(shown.iter().filter_map(|l| l.new).collect(), before.iter().filter(|l| l.new.is_some()).count());
        out.push_str(&format!("@@ -{old} +{new} @@\n"));
        for line in shown {
            out.push(match line.side {
                Side::Same => ' ',
                Side::Removed => '-',
                Side::Added => '+',
            });
            out.push_str(line.text);
            out.push('\n');
            if !line.eol {
                out.push_str("\\ No newline at end of file\n");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_and_simple_edits() {
        assert_eq!(unified("a\n", "a\n", "a/x", "b/x"), "");
        let d = unified("a\nb\nc\n", "a\nB\nc\n", "a/x", "b/x");
        assert_eq!(d, "--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n");
        let added = unified("", "x\ny\n", "/dev/null", "b/x");
        assert_eq!(added, "--- /dev/null\n+++ b/x\n@@ -0,0 +1,2 @@\n+x\n+y\n");
        let removed = unified("x\n", "", "a/x", "/dev/null");
        assert_eq!(removed, "--- a/x\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-x\n");
        let eol = unified("a", "b", "a/x", "b/x");
        assert!(eol.contains("-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n"));
    }

    #[test]
    fn separate_hunks_and_minimal_script() {
        let old: String = (1..=30).map(|n| format!("{n}\n")).collect();
        let new: String = (1..=30)
            .map(|n| match n {
                3 => "three\n".to_owned(),
                27 => "27\nextra\n".to_owned(),
                n => format!("{n}\n"),
            })
            .collect();
        let d = unified(&old, &new, "a", "b");
        assert_eq!(d.matches("@@ ").count(), 2, "{d}");
        assert!(d.contains("@@ -1,6 +1,6 @@\n 1\n 2\n-3\n+three\n 4\n 5\n 6\n"), "{d}");
        assert!(d.contains("@@ -25,6 +25,7 @@\n 25\n 26\n 27\n+extra\n 28\n 29\n 30\n"), "{d}");
        let a = ["a", "b", "c", "a", "b", "b", "a"];
        let b = ["c", "b", "a", "b", "a", "c"];
        let ops = myers(&a, &b, 100).unwrap();
        assert_eq!(ops.iter().filter(|&&o| o != Op::Keep).count(), 5);
        let (mut i, mut j) = (0, 0);
        for op in ops {
            match op {
                Op::Keep => {
                    assert_eq!(a[i], b[j]);
                    (i, j) = (i + 1, j + 1);
                }
                Op::Delete => i += 1,
                Op::Insert => j += 1,
            }
        }
        assert_eq!((i, j), (a.len(), b.len()));
    }

    #[test]
    fn changes_leave_out_distant_lines() {
        let old: String = (1..=20).map(|n| format!("{n}\r\n")).collect();
        let new = old.replace("2\r\n3", "2\r\nµ\r\n3").replace("19\r\n", "");
        let lines = lines(&old, &new);
        assert_eq!(counts(&lines), (1, 1));
        assert_eq!(changes(&lines), "  1\n  2\n+ µ\n  3\n  4\n  5\n…\n  16\n  17\n  18\n- 19\n  20\n");
    }

    #[test]
    fn large_rewrites_fall_back_to_replacement() {
        let old: String = (0..1500).map(|n| format!("old {n}\n")).collect();
        let new: String = (0..1500).map(|n| format!("new {n}\n")).collect();
        let d = unified(&old, &new, "a", "b");
        assert!(d.starts_with("--- a\n+++ b\n@@ -1,1500 +1,1500 @@\n-old 0\n"));
        assert_eq!(d.lines().filter(|l| l.starts_with('-') && !l.starts_with("---")).count(), 1500);
    }
}

//! File-list sorting primitives.
//! `compare_names` mirrors `FileExplorerState.sortFiles` NAME column exactly
//! (case-insensitive lexicographic). `natural_cmp` is an additional
//! numeric-aware comparator used by media/library grouping sorts.

use std::cmp::Ordering;

/// Columns mirroring Kotlin `FileColumnType` numeric order for the subset
/// the JNI sort handles: 0=NAME, 1=DATE, 2=SIZE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Date,
    Size,
}

impl SortColumn {
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Name),
            1 => Some(Self::Date),
            2 => Some(Self::Size),
            _ => None,
        }
    }
}

/// Kotlin NAME compare: `f1.name.lowercase().compareTo(f2.name.lowercase())`.
/// Allocates (full Unicode lowercase); hot paths must use `sort_indices`,
/// which precomputes lowercase keys once per sort instead.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// Numeric-aware ("natural") case-insensitive comparison:
/// digit runs compare by numeric value (longer run wins, then lexicographic).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    let mut tiebreak: Option<Ordering> = None;
    loop {
        if i >= a_chars.len() && j >= b_chars.len() {
            return tiebreak.unwrap_or(Ordering::Equal);
        }
        if i >= a_chars.len() {
            return Ordering::Less;
        }
        if j >= b_chars.len() {
            return Ordering::Greater;
        }
        let (ca, cb) = (a_chars[i], b_chars[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let start_a = i;
            let start_b = j;
            while i < a_chars.len() && a_chars[i].is_ascii_digit() {
                i += 1;
            }
            while j < b_chars.len() && b_chars[j].is_ascii_digit() {
                j += 1;
            }
            let run_a: String = a_chars[start_a..i].iter().collect::<String>().trim_start_matches('0').to_string();
            let run_b: String = b_chars[start_b..j].iter().collect::<String>().trim_start_matches('0').to_string();
            let ord = run_a.len().cmp(&run_b.len()).then_with(|| run_a.cmp(&run_b));
            if ord != Ordering::Equal {
                return ord;
            }
            // Same numeric value: fewer leading zeros sorts first (tiebreak).
            if tiebreak.is_none() {
                let len_a = i - start_a;
                let len_b = j - start_b;
                if len_a != len_b {
                    tiebreak = Some(len_a.cmp(&len_b));
                }
            }
            continue;
        }
        let ord = ca.to_lowercase().cmp(cb.to_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
        i += 1;
        j += 1;
    }
}

/// Stable index permutation for the Kotlin sort: directories always first
/// (never inverted by `ascending`, matching `sortFiles`), then the column
/// comparison, inverted when descending.
pub fn sort_indices(
    names: &[String],
    is_dir: &[bool],
    lengths: &[i64],
    modified: &[i64],
    column: SortColumn,
    ascending: bool,
) -> Vec<i32> {
    let n = names.len().min(is_dir.len()).min(lengths.len()).min(modified.len());
    // Wave-2 perf: precompute lowercase name keys ONCE (decorate-sort-
    // undecorate). Wave 1 lowercased both operands on every comparison,
    // allocating 2 Strings per compare (O(n log n) allocations per sort).
    let lower_keys: Vec<String> = if column == SortColumn::Name {
        names[..n].iter().map(|name| name.to_lowercase()).collect()
    } else {
        Vec::new()
    };
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| {
        match (is_dir[a], is_dir[b]) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        let ord = match column {
            SortColumn::Name => lower_keys[a].cmp(&lower_keys[b]),
            SortColumn::Date => modified[a].cmp(&modified[b]),
            SortColumn::Size => lengths[a].cmp(&lengths[b]),
        };
        if ascending {
            ord
        } else {
            ord.reverse()
        }
    });
    idx.into_iter().map(|i| i as i32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_compare_is_case_insensitive_lexicographic() {
        assert_eq!(compare_names("Beta", "alpha"), Ordering::Greater);
        assert_eq!(compare_names("a", "A"), Ordering::Equal);
    }

    #[test]
    fn natural_orders_numbers() {
        assert_eq!(natural_cmp("file2", "file10"), Ordering::Less);
        assert_eq!(natural_cmp("File10", "file2"), Ordering::Greater);
        assert_eq!(natural_cmp("a01", "a1"), Ordering::Greater); // fewer leading zeros sorts first
    }

    #[test]
    fn sort_indices_dirs_first_not_inverted() {
        let names = vec!["b.txt".to_string(), "adir".to_string(), "a.txt".to_string()];
        let dirs = vec![false, true, false];
        let lens = vec![2i64, 0, 1];
        let mods = vec![0i64, 0, 0];
        // Ascending by name: dir first, then a.txt, b.txt
        assert_eq!(sort_indices(&names, &dirs, &lens, &mods, SortColumn::Name, true), vec![1, 2, 0]);
        // Descending: dir STILL first (Kotlin quirk), then b.txt, a.txt
        assert_eq!(sort_indices(&names, &dirs, &lens, &mods, SortColumn::Name, false), vec![1, 0, 2]);
        // By size ascending among files: a.txt(1) before b.txt(2)
        assert_eq!(sort_indices(&names, &dirs, &lens, &mods, SortColumn::Size, true), vec![1, 2, 0]);
    }
}

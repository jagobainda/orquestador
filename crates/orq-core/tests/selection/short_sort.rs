use orq_core::selection::SelectionError;
use orq_core::selection::short_sort::sort_by_less;
use serde::Deserialize;

#[derive(Deserialize)]
struct SortCase {
    name: String,
    cyclic: bool,
    values: Vec<i32>,
    order: Vec<usize>,
    comparisons: Vec<[usize; 2]>,
}

#[test]
fn short_sort_matches_python_order_and_comparison_trace() {
    let cases: Vec<SortCase> =
        serde_json::from_str(include_str!("python_short_sort.json")).unwrap();
    for case in cases {
        let mut order: Vec<_> = (0..case.values.len()).collect();
        let mut comparisons = Vec::new();
        sort_by_less(&mut order, |&left, &right| {
            comparisons.push([left, right]);
            let left = case.values[left];
            let right = case.values[right];
            if case.cyclic {
                matches!((right - left).rem_euclid(5), 1 | 2)
            } else {
                left < right
            }
        })
        .unwrap();
        assert_eq!(order, case.order, "{}", case.name);
        assert_eq!(comparisons, case.comparisons, "{}", case.name);
    }
}

#[test]
fn short_sort_stops_before_the_merge_path() {
    let mut values: Vec<_> = (0..64).rev().collect();
    assert_eq!(
        sort_by_less(&mut values, |_, _| unreachable!()),
        Err(SelectionError::CyclicRanking)
    );
    assert!(values.iter().copied().eq((0..64).rev()));

    sort_by_less(&mut values[1..], |left, right| left < right).unwrap();
    assert!(values[1..].iter().copied().eq(0..63));
}

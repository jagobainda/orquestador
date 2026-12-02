use super::SelectionError;

const MAX_MINRUN: usize = 64;

pub(super) fn sort_by_less<T>(
    values: &mut [T],
    mut is_less: impl FnMut(&T, &T) -> bool,
) -> Result<(), SelectionError> {
    if values.len() >= MAX_MINRUN {
        return Err(SelectionError::CyclicRanking);
    }
    if values.len() < 2 {
        return Ok(());
    }

    let run_end = count_run(values, &mut is_less);
    for pivot in run_end..values.len() {
        let (mut left, mut right) = (0, pivot);
        while left < right {
            let middle = (left + right) / 2;
            if is_less(&values[pivot], &values[middle]) {
                right = middle;
            } else {
                left = middle + 1;
            }
        }
        values[left..=pivot].rotate_right(1);
    }
    Ok(())
}

fn count_run<T>(values: &mut [T], is_less: &mut impl FnMut(&T, &T) -> bool) -> usize {
    let mut end = ascending_end(values, 1, is_less);
    if end == values.len() {
        return end;
    }
    if end > 1 {
        if is_less(&values[0], &values[end - 1]) {
            return end;
        }
        values[..end].reverse();
    }

    let mut equal_start = end;
    end += 1;
    while end < values.len() {
        if is_less(&values[end], &values[end - 1]) {
            values[equal_start..end].reverse();
            equal_start = end;
        } else if is_less(&values[end - 1], &values[end]) {
            break;
        }
        end += 1;
    }
    values[equal_start..end].reverse();
    values[..end].reverse();
    ascending_end(values, end, is_less)
}

fn ascending_end<T>(
    values: &[T],
    mut end: usize,
    is_less: &mut impl FnMut(&T, &T) -> bool,
) -> usize {
    while end < values.len() && !is_less(&values[end], &values[end - 1]) {
        end += 1;
    }
    end
}

#[cfg(test)]
#[path = "../../tests/selection/short_sort.rs"]
mod tests;

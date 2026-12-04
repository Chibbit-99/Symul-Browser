use symul_content_primitives::page_coverage::{PageRange, pages_in};

fn range(from: u32, to: u32) -> PageRange {
    PageRange { from, to }
}

#[test]
fn unordered_adjacent_ranges_merge_with_no_duplicates() {
    let input = [range(6, 8), range(2, 5), range(3, 4), range(11, 11)];
    let selected: Vec<_> = pages_in(&input).collect();
    assert_eq!(selected, [2, 3, 4, 5, 6, 7, 8, 11]);
}

#[test]
fn coverage_grows_with_ranges_not_document_size() {
    let input = [range(0, 3), range(9, 8), range(1, u32::MAX)];
    let first_three: Vec<_> = pages_in(&input).take(3).collect();
    assert_eq!(first_three, [1, 2, 3]);
    let maximum = u32::MAX;
    let input = [range(maximum, maximum), range(maximum - 1, maximum)];
    let last_two: Vec<_> = pages_in(&input).collect();
    assert_eq!(last_two, [maximum - 1, maximum]);
    assert_eq!(pages_in(&[range(0, 0), range(4, 3)]).next(), None);
}

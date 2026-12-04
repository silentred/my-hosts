pub(crate) fn move_before(ids: &[String], dragged: &str, target: &str) -> Option<Vec<String>> {
    if dragged == target
        || !ids.iter().any(|id| id == dragged)
        || !ids.iter().any(|id| id == target)
    {
        return None;
    }
    let mut reordered = ids
        .iter()
        .filter(|id| id.as_str() != dragged)
        .cloned()
        .collect::<Vec<_>>();
    let target_index = reordered.iter().position(|id| id == target)?;
    reordered.insert(target_index, dragged.to_owned());
    Some(reordered)
}

pub(crate) fn move_by(ids: &[String], selected: &str, delta: isize) -> Option<Vec<String>> {
    let index = ids.iter().position(|id| id == selected)?;
    let destination = index.checked_add_signed(delta)?;
    if destination >= ids.len() {
        return None;
    }
    let mut reordered = ids.to_vec();
    reordered.swap(index, destination);
    Some(reordered)
}

pub(crate) fn move_to_end(ids: &[String], dragged: &str) -> Option<Vec<String>> {
    let index = ids.iter().position(|id| id == dragged)?;
    if index + 1 == ids.len() {
        return None;
    }
    let mut reordered = ids
        .iter()
        .filter(|id| id.as_str() != dragged)
        .cloned()
        .collect::<Vec<_>>();
    reordered.push(dragged.to_owned());
    Some(reordered)
}

#[cfg(test)]
mod tests {
    use super::{move_before, move_by, move_to_end};

    fn ids() -> Vec<String> {
        ["a", "b", "c", "d"].map(String::from).into()
    }

    #[test]
    fn drag_moves_the_exact_id_before_the_drop_target() {
        assert_eq!(move_before(&ids(), "d", "b").unwrap(), ["a", "d", "b", "c"]);
        assert_eq!(move_before(&ids(), "a", "d").unwrap(), ["b", "c", "a", "d"]);
    }

    #[test]
    fn invalid_or_noop_drops_do_not_create_a_reorder_request() {
        assert_eq!(move_before(&ids(), "a", "a"), None);
        assert_eq!(move_before(&ids(), "missing", "a"), None);
        assert_eq!(move_before(&ids(), "a", "missing"), None);
    }

    #[test]
    fn keyboard_move_swaps_only_the_selected_adjacent_pair() {
        assert_eq!(move_by(&ids(), "c", -1).unwrap(), ["a", "c", "b", "d"]);
        assert_eq!(move_by(&ids(), "b", 1).unwrap(), ["a", "c", "b", "d"]);
    }

    #[test]
    fn keyboard_move_rejects_boundaries_and_unknown_ids() {
        assert_eq!(move_by(&ids(), "a", -1), None);
        assert_eq!(move_by(&ids(), "d", 1), None);
        assert_eq!(move_by(&ids(), "missing", 1), None);
    }

    #[test]
    fn terminal_drop_reaches_the_last_position_from_either_end() {
        assert_eq!(move_to_end(&ids(), "a").unwrap(), ["b", "c", "d", "a"]);
        assert_eq!(move_to_end(&ids(), "c").unwrap(), ["a", "b", "d", "c"]);
        assert_eq!(move_to_end(&ids(), "d"), None);
        assert_eq!(move_to_end(&ids(), "missing"), None);
    }
}

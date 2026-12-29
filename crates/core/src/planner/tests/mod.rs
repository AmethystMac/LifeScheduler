use super::*;

#[test]
fn a_block_is_called_what_the_user_calls_it() {
    let label = |kind: BlockKind| kind.label();
    assert_eq!(label(BlockKind::Fixed("dinner".to_owned())), "Dinner");
    assert_eq!(label(BlockKind::Task("LeetCode".to_owned())), "LeetCode");
    assert_eq!(label(BlockKind::Allowance("Games".to_owned())), "Games");
    assert_eq!(label(BlockKind::Work), "Work");
    assert_eq!(label(BlockKind::Free), "Free");
}

#[test]
fn a_category_is_written_as_in_the_config_and_a_strange_name_is_no_problem() {
    assert_eq!(BlockKind::Task("vim".to_owned()).label(), "vim");
    assert_eq!(BlockKind::Fixed("éclair".to_owned()).label(), "Éclair");
    assert_eq!(BlockKind::Fixed(String::new()).label(), "");
}

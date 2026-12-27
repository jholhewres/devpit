use super::refusal;
use crate::SyncError;

#[test]
fn an_older_servers_plan_is_not_repeated_to_the_person() {
    let told = refusal(402, "Sync is part of a plan".to_owned()).to_string();
    assert_eq!(told, "devpit.app refused: this account cannot sync there");
}

#[test]
fn any_other_refusal_keeps_the_servers_words() {
    assert_eq!(
        refusal(403, "not from here".to_owned()),
        SyncError::Refused("not from here".to_owned())
    );
}

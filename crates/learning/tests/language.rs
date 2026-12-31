use desk_core::i18n::{placeholder, set_english, tr};
use desk_learning::{COMMANDS, Course};

#[test]
fn live_switch_keeps_redis_data_and_localizes_help() {
    assert_eq!(tr("删除"), "删除");
    let mut course = Course::new(Default::default());
    course.submit("SET demo 删除");
    set_english(true);
    assert_eq!(tr("删除"), "Delete");
    assert_eq!(placeholder("测试连接"), Some("Test"));
    for cmd in COMMANDS {
        let help = cmd.help();
        assert!(!help.chars().any(|c| ('一'..='龥').contains(&c)), "{help}");
    }
    course.submit("GET demo");
    assert!(course.room().log().back().unwrap().output.contains("删除"));
    set_english(false);
    assert_eq!(tr("删除"), "删除");
}

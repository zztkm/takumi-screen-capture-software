use super::*;
use serde_json::{json, Value};

fn release(tag: &str, prerelease: bool) -> Value {
    json!({
        "tag_name": tag,
        "draft": false,
        "prerelease": prerelease,
        "assets": [{"name": INSTALLER, "state": "uploaded"}]
    })
}

fn select(channel: Channel, current: &str, releases: &[Value]) -> Option<String> {
    check_with(channel, current, |page| {
        assert_eq!(page, 1);
        Ok(serde_json::to_vec(releases).unwrap())
    })
    .unwrap()
}

#[test]
fn calver_order_is_numeric_and_stable_supersedes_its_dev_builds() {
    let ordered = [
        "2026.9.0",
        "2026.10.0-dev",
        "2026.10.0-dev.1",
        "2026.10.0-dev.2",
        "2026.10.0-dev.10",
        "2026.10.0-dev.18446744073709551616",
        "2026.10.0",
        "2026.10.1-dev",
        "2026.12.65535",
        "2027.1.0",
    ];
    assert!(ordered
        .windows(2)
        .all(|pair| Version::parse(pair[0]).unwrap() < Version::parse(pair[1]).unwrap()));
    for tag in [
        "v2026.12.0",
        "026.12.0",
        "0999.12.0",
        "2026.02.0",
        "2026.0.0",
        "2026.13.0",
        "2026.12.00",
        "2026.12.65536",
        "2026.12.0-",
        "2026.12.0-dev.0",
        "2026.12.0-dev.01",
        "2026.12.0-rc.1",
        "2026.12.0+foo",
        "2026.12.0/../2027.1.0",
        "2026.12.0\n",
    ] {
        assert!(Version::parse(tag).is_none(), "{tag:?}");
    }
}

#[test]
fn channels_select_by_version_without_recommending_a_downgrade() {
    let releases = [
        release("2026.12.0-dev.2", true),
        release("2026.11.0", false),
        release("2026.12.0-dev.10", true),
        release("2026.10.5", false),
    ];
    assert_eq!(
        select(Channel::default(), "2026.10.0", &releases).as_deref(),
        Some("2026.11.0")
    );
    assert_eq!(
        select(Channel::Development, "2026.10.0", &releases).as_deref(),
        Some("2026.12.0-dev.10")
    );
    assert_eq!(select(Channel::Stable, "2026.12.0-dev.2", &releases), None);
    assert_eq!(
        select(Channel::Development, "2026.12.0-dev.10", &releases),
        None
    );

    let stable = [
        release("2026.12.0", false),
        release("2026.12.0-dev.10", true),
    ];
    for channel in [Channel::Stable, Channel::Development] {
        assert_eq!(
            select(channel, "2026.12.0-dev.10", &stable).as_deref(),
            Some("2026.12.0")
        );
    }
}

#[test]
fn drafts_unrecognized_tags_and_releases_without_an_uploaded_installer_are_skipped() {
    let mut draft = release("2027.8.0", false);
    draft["draft"] = json!(true);
    let mut missing = release("2027.7.0", false);
    missing["assets"] = json!([{ "name": "source.zip", "state": "uploaded" }]);
    let mut pending = release("2027.6.0", false);
    pending["assets"][0]["state"] = json!("new");
    let releases = [
        draft,
        missing,
        pending,
        release("2027.5.0", true),
        release("2027.4.0-dev", false),
        release("other-tag", false),
        release("2027.3.0", false),
    ];
    assert_eq!(
        select(Channel::Development, "2026.12.0", &releases).as_deref(),
        Some("2027.3.0")
    );
}

#[test]
fn checks_later_pages_before_returning_a_result() {
    let first = serde_json::to_vec(&vec![release("2027.1.0-dev.1", true); PAGE_SIZE]).unwrap();
    let second = serde_json::to_vec(&[release("2026.12.4", false)]).unwrap();
    let result = check_with(Channel::Stable, "2026.12.0", |page| match page {
        1 => Ok(first.clone()),
        2 => Ok(second.clone()),
        _ => panic!("unexpected page"),
    })
    .unwrap();
    assert_eq!(result.as_deref(), Some("2026.12.4"));
    assert!(check_with(Channel::Stable, "2026.12.0", |_| Ok(first.clone())).is_err());
    assert!(check_with(Channel::Stable, "2026.12.0", |_| Ok(b"{}".to_vec())).is_err());
}

#[test]
fn channel_setting_is_stable_by_default_and_round_trips() -> Result<()> {
    let key = HSTRING::from(format!(
        "Software\\TSCS-Test-UpdateChannel-{}",
        std::process::id()
    ));
    struct Cleanup(PCWSTR);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            unsafe {
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, self.0);
            }
        }
    }
    let key = PCWSTR(key.as_ptr());
    let _cleanup = Cleanup(key);
    assert_eq!(Channel::load_from(key)?, Channel::Stable);
    for channel in [Channel::Development, Channel::Stable] {
        channel.save_to(key)?;
        assert_eq!(Channel::load_from(key)?, channel);
    }
    let unknown = 2u32;
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            CHANNEL_VALUE,
            REG_DWORD.0,
            Some((&raw const unknown).cast()),
            size_of_val(&unknown) as u32,
        )
        .ok()?;
    }
    assert!(Channel::load_from(key).is_err());
    Ok(())
}

#[test]
#[ignore = "requires internet access to the public GitHub Releases API"]
fn checks_public_releases_over_https() -> Result<()> {
    check(Channel::Stable)?;
    check(Channel::Development)?;
    Ok(())
}

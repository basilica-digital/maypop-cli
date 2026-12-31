use std::path::PathBuf;

pub fn maypop_bin() -> PathBuf {
    let name = format!("maypop{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().expect("current test executable");
    exe.ancestors()
        .skip(1)
        .take(5)
        .map(|dir| dir.join(&name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("locate {name} from {}", exe.display()))
}

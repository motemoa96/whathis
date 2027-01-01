use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/whathis.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // 다른 링커는 아래 두 가지를 넣지 못한다. 아이콘 없이 만들어지지 않게 여기서 멈춘다.
    let linker = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    assert_eq!(linker, "msvc", "MSVC 도구로만 빌드할 수 있습니다");

    let root = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set");
    let manifest = Path::new(&root).join("app.manifest");
    println!("cargo:rustc-link-arg-bin=whathis=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=whathis=/MANIFESTINPUT:{}",
        manifest.display()
    );

    // 시험 실행 파일에도 넣어 창과 트레이가 쓰는 아이콘을 확인한다.
    let ico = fs::read(Path::new(&root).join("assets/whathis.ico")).expect("whathis.ico");
    let out = env::var("OUT_DIR").expect("OUT_DIR not set");
    let res = Path::new(&out).join("whathis.res");
    fs::write(&res, icon_resources(&ico)).expect("whathis.res");
    println!("cargo:rustc-link-arg={}", res.display());
}

/// .ico를 링커가 받는 .res로 바꾼다. 그림(RT_ICON)은 1번부터, 그 목록(RT_GROUP_ICON)은 1번이다.
fn icon_resources(ico: &[u8]) -> Vec<u8> {
    assert_eq!(ico[..4], [0, 0, 1, 0], "아이콘 파일이 아닙니다");
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    assert_ne!(count, 0, "whathis.ico에 그림이 없습니다");
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;

    let mut res = Vec::new();
    // .res는 빈 자원으로 시작한다.
    add(&mut res, 0, 0, &[]);
    let mut group = ico[..6].to_vec();
    for id in 1..=count {
        let entry = 16 * usize::from(id) - 10;
        let (size, offset) = (number(entry + 8), number(entry + 12));
        add(&mut res, 3, id, &ico[offset..offset + size]);
        // 목록에는 파일 안의 위치 대신 그림의 번호를 적는다.
        group.extend(&ico[entry..entry + 12]);
        group.extend(id.to_le_bytes());
    }
    add(&mut res, 14, 1, &group);
    res
}

/// 자원 하나. 종류와 이름은 번호이고, 머리글은 언제나 32바이트다.
fn add(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes());
    for number in [0xFFFF, kind, 0xFFFF, name] {
        res.extend(number.to_le_bytes());
    }
    res.extend([0; 16]);
    res.extend(data);
    res.resize(res.len().next_multiple_of(4), 0);
}

//! Puts the icon of the app in the Windows program.
//!
//! The Explorer and the taskbar read it from the resources of the `.exe`. They come from a
//! compiled resource file (`.res`), which the linker of Visual Studio takes as it is: this
//! writes one from `assets/windows/icon.ico`, so that no resource compiler and no crate is
//! needed. On another system it does nothing.

use std::env;
use std::fs;
use std::path::PathBuf;

const ICON: &str = "assets/windows/icon.ico";

/// The resource types of one picture of an icon, and of the list of its pictures.
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

/// The name of the icon of a program (`IDI_APPLICATION`).
const APP_ICON: u16 = 32512;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    let target = |name: &str| env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let ico = fs::read(ICON).expect("the icon");
    let file = PathBuf::from(target("OUT_DIR")).join("icon.res");
    fs::write(&file, resources(&ico)).expect("the resource file");
    println!("cargo:rustc-link-arg-bins={}", file.display());
}

/// The `.res` file of an `.ico` file: an entry for each picture, then their list.
///
/// Both files start their list with the same 6 bytes, the last two of which count the
/// pictures. The entries differ at their end: where an `.ico` has the place of the picture in
/// the file (4 bytes), a program has the number of its resource (2 bytes).
fn resources(ico: &[u8]) -> Vec<u8> {
    let number = |at: usize| {
        let bytes = ico[at..at + 4].try_into().expect("four bytes");
        u32::from_le_bytes(bytes) as usize
    };
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut list = ico[..6].to_vec();
    // The empty entry every `.res` file of 32 bits starts with.
    let mut file = Vec::new();
    push(&mut file, 0, 0, &[]);
    for index in 0..count {
        let entry = 6 + 16 * usize::from(index);
        let (size, start) = (number(entry + 8), number(entry + 12));
        push(&mut file, RT_ICON, index + 1, &ico[start..start + size]);
        list.extend_from_slice(&ico[entry..entry + 12]);
        list.extend_from_slice(&(index + 1).to_le_bytes());
    }
    push(&mut file, RT_GROUP_ICON, APP_ICON, &list);
    file
}

/// Adds the resource `name` of type `kind`: a header of 32 bytes, then `data` up to a multiple
/// of 4 bytes.
fn push(file: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    let size = u32::try_from(data.len()).expect("a small resource");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend_from_slice(&32_u32.to_le_bytes());
    // A type and a name given by number.
    for number in [0xFFFF, kind, 0xFFFF, name] {
        file.extend_from_slice(&number.to_le_bytes());
    }
    // No version, no flags, no language, no characteristics.
    file.extend_from_slice(&[0; 16]);
    file.extend_from_slice(data);
    file.resize(file.len().next_multiple_of(4), 0);
}

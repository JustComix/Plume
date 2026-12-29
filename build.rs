//! Puts the icon, version details and manifest into the exe, without needing a resource compiler.
fn u16s(s: &str) -> Vec<u8> { s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() }
fn pad(v: &mut Vec<u8>) { while v.len() % 4 != 0 { v.push(0) } }
fn res(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for v in [0xFFFF, kind, 0xFFFF, name] { out.extend(v.to_le_bytes()) }
    out.extend(0u32.to_le_bytes());
    out.extend(0x1030u16.to_le_bytes());
    out.extend(0x0409u16.to_le_bytes());
    out.extend([0; 8]);
    out.extend(data);
    pad(out);
}
/// One block of the version resource. Text lengths count characters, others count bytes.
fn block(key: &str, text: bool, val: &[u8], kids: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    b.extend(((if text { val.len() / 2 } else { val.len() }) as u16).to_le_bytes());
    b.extend((text as u16).to_le_bytes());
    b.extend(u16s(key));
    pad(&mut b);
    b.extend(val);
    for k in kids { pad(&mut b); b.extend(k) }
    let n = b.len() as u16;
    b[..2].copy_from_slice(&n.to_le_bytes());
    b
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets");
    let mut out = vec![];
    // Every resource file starts with an empty entry.
    out.extend([0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend([0; 16]);
    let ico = std::fs::read("assets/plume.ico").unwrap();
    let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut group = ico[..6].to_vec();
    for i in 0..n {
        let e = &ico[6 + i * 16..22 + i * 16];
        let at = |o: usize| u32::from_le_bytes(e[o..o + 4].try_into().unwrap()) as usize;
        res(&mut out, 3, i as u16 + 1, &ico[at(12)..at(12) + at(8)]);
        group.extend(&e[..12]);
        group.extend((i as u16 + 1).to_le_bytes());
    }
    res(&mut out, 14, 1, &group);
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let p: Vec<u32> = ver.split('.').map(|x| x.parse().unwrap()).collect();
    let (hi, lo) = (p[0] << 16 | p[1], p[2] << 16);
    let fixed: Vec<u8> = [0xFEEF04BD, 0x10000, hi, lo, hi, lo, 0x3F, 0, 0x40004, 1, 0, 0, 0].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
    let text: Vec<Vec<u8>> = [("CompanyName", "JustComix"), ("FileDescription", "Plume"), ("FileVersion", &ver), ("InternalName", "Plume"), ("LegalCopyright", "Copyright (c) 2026 JustComix"), ("OriginalFilename", "Plume.exe"), ("ProductName", "Plume"), ("ProductVersion", &ver)].iter().map(|(k, v)| block(k, true, &u16s(v), &[])).collect();
    let v = block("VS_VERSION_INFO", false, &fixed, &[
        block("StringFileInfo", true, &[], &[block("040904b0", true, &[], &text)]),
        block("VarFileInfo", true, &[], &[block("Translation", false, &[9, 4, 0xB0, 4], &[])]),
    ]);
    res(&mut out, 16, 1, &v);
    res(&mut out, 24, 1, &std::fs::read("assets/plume.manifest").unwrap());
    let f = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("plume.res");
    std::fs::write(&f, out).unwrap();
    println!("cargo:rustc-link-arg-bins={}", f.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
}

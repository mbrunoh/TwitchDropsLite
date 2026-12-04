//! Embute os ícones no .exe sem crate extra nem rc.exe: monta um .res (RT_ICON + RT_GROUP_ICON)
//! a partir dos .ico e passa ao linker do MSVC, que aceita .res direto.
//! Grupo 1 = ativo (também o ícone do .exe), grupo 2 = ocioso.

use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn u16le(v: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([v[i], v[i + 1]])
}

fn u32le(v: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]])
}

/// Uma entrada do .res: cabeçalho de 32 bytes (tipo e nome numéricos) + dados alinhados a 4.
fn entry(res: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes());
    res.extend([0xFF, 0xFF]);
    res.extend(kind.to_le_bytes());
    res.extend([0xFF, 0xFF]);
    res.extend(id.to_le_bytes());
    res.extend(0u32.to_le_bytes()); // DataVersion
    res.extend(flags.to_le_bytes());
    res.extend(0u16.to_le_bytes()); // idioma neutro
    res.extend(0u32.to_le_bytes()); // Version
    res.extend(0u32.to_le_bytes()); // Characteristics
    res.extend(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let mut res = Vec::new();
    entry(&mut res, 0, 0, 0, &[]); // cabeçalho vazio que marca um .res de 32 bits
    let mut next_image = 1u16;
    for (group, file) in [(1u16, "assets/icon_on.ico"), (2, "assets/icon_off.ico")] {
        let ico = std::fs::read(file).unwrap_or_else(|e| panic!("{file}: {e}"));
        let count = u16le(&ico, 4) as usize;
        let mut dir = ico[0..6].to_vec();
        for i in 0..count {
            let e = 6 + i * 16;
            let (size, offset) = (u32le(&ico, e + 8) as usize, u32le(&ico, e + 12) as usize);
            entry(&mut res, RT_ICON, next_image, 0x1010, &ico[offset..offset + size]);
            dir.extend(&ico[e..e + 12]); // largura, altura, cores, reservado, planos, bits, tamanho
            dir.extend(next_image.to_le_bytes());
            next_image += 1;
        }
        entry(&mut res, RT_GROUP_ICON, group, 0x1030, &dir);
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icons.res");
    std::fs::write(&out, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

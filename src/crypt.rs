//! Standard security handler (revisions 2-6), decryption only.
//! PDF/A forbids encryption, so encrypted inputs are decrypted on load.

use crate::object::{Dict, Object};
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    None,
    Rc4,
    Aes128,
    Aes256,
}

#[derive(Debug)]
pub struct Decryptor {
    key: Vec<u8>,
    rev: i64,
    stm: Method,
    str_: Method,
    pub encrypt_metadata: bool,
}

pub fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = core::array::from_fn(|i| i as u8);
    let mut j: u8 = 0;
    if key.is_empty() {
        return data.to_vec();
    }
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            b ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
        })
        .collect()
}

fn aes_cbc_decrypt(key: &[u8], iv: &[u8; 16], data: &[u8], unpad: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut prev = *iv;
    macro_rules! run {
        ($c:expr) => {{
            let c = $c;
            for chunk in data.chunks_exact(16) {
                let mut block = aes::Block::try_from(chunk).unwrap();
                c.decrypt_block(&mut block);
                for i in 0..16 {
                    out.push(block[i] ^ prev[i]);
                }
                prev.copy_from_slice(chunk);
            }
        }};
    }
    match key.len() {
        16 => run!(aes::Aes128::new_from_slice(key).unwrap()),
        32 => run!(aes::Aes256::new_from_slice(key).unwrap()),
        _ => return data.to_vec(),
    }
    if unpad
        && let Some(&p) = out.last()
        && (1..=16).contains(&p)
        && out.len() >= p as usize
    {
        let n = out.len() - p as usize;
        if out[n..].iter().all(|&b| b == p) {
            out.truncate(n);
        }
    }
    out
}

fn aes128_cbc_encrypt_nopad(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let c = aes::Aes128::new_from_slice(key).unwrap();
    let mut prev = [0u8; 16];
    prev.copy_from_slice(&iv[..16]);
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.as_chunks::<16>().0 {
        let mut x = [0u8; 16];
        for i in 0..16 {
            x[i] = chunk[i] ^ prev[i];
        }
        let mut block = aes::Block::from(x);
        c.encrypt_block(&mut block);
        prev.copy_from_slice(&block);
        out.extend_from_slice(&block);
    }
    out
}

fn bytes(d: &Dict, k: &str) -> Vec<u8> {
    d.get(k)
        .and_then(|o| o.as_string())
        .map(|s| s.to_vec())
        .unwrap_or_default()
}

fn method_for(enc: &Dict, cf_name: Option<&[u8]>, v: i64) -> Method {
    if v < 4 {
        return Method::Rc4;
    }
    let Some(name) = cf_name else {
        return Method::None;
    };
    if name == b"Identity" {
        return Method::None;
    }
    let cfm = enc
        .get("CF")
        .and_then(|o| o.as_dict())
        .and_then(|cf| cf.get(std::str::from_utf8(name).unwrap_or("")))
        .and_then(|o| o.as_dict())
        .and_then(|d| d.name("CFM").map(|n| n.to_vec()));
    match cfm.as_deref() {
        Some(b"V2") => Method::Rc4,
        Some(b"AESV2") => Method::Aes128,
        Some(b"AESV3") => Method::Aes256,
        Some(b"None") => Method::None,
        _ => {
            if v >= 5 {
                Method::Aes256
            } else {
                Method::Rc4
            }
        }
    }
}

/// R6 hash (ISO 32000-2 algorithm 2.B).
fn hash_r6(password: &[u8], salt: &[u8], udata: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(password);
    h.update(salt);
    h.update(udata);
    let mut k: Vec<u8> = h.finalize().to_vec();
    let mut round = 0usize;
    loop {
        let mut k1 = Vec::with_capacity(64 * (password.len() + k.len() + udata.len()));
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        let e = aes128_cbc_encrypt_nopad(&k[..16], &k[16..32], &k1);
        let sum: u32 = e[..16].iter().map(|&b| b as u32).sum();
        k = match sum % 3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        round += 1;
        let last = *e.last().unwrap() as usize;
        if round >= 64 && last <= round - 32 {
            break;
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&k[..32]);
    out
}

impl Decryptor {
    /// Build a decryptor with the empty user password (or empty owner password).
    pub fn new(enc: &Dict, id0: &[u8], password: &[u8]) -> Option<Decryptor> {
        if enc.name("Filter").is_some_and(|f| f != b"Standard") {
            return None;
        }
        let v = enc.get("V").and_then(|o| o.as_i64()).unwrap_or(0);
        let r = enc.get("R").and_then(|o| o.as_i64()).unwrap_or(2);
        let o = bytes(enc, "O");
        let u = bytes(enc, "U");
        let p = enc.get("P").and_then(|o| o.as_i64()).unwrap_or(-1) as i32;
        let encrypt_metadata = enc
            .get("EncryptMetadata")
            .and_then(|o| o.as_bool())
            .unwrap_or(true);
        let stm = method_for(enc, enc.name("StmF"), v);
        let str_ = method_for(enc, enc.name("StrF"), v);
        let identity_only = stm == Method::None && str_ == Method::None;
        let key = if r >= 5 {
            match Self::key_r6(enc, &o, &u, r, password) {
                Some(k) => k,
                // only attachments are encrypted (AuthEvent EFOpen): the
                // document itself needs no key
                None if identity_only => Vec::new(),
                None => return None,
            }
        } else if !password.is_empty() {
            let len = if v == 1 {
                5
            } else {
                (enc.get("Length").and_then(|o| o.as_i64()).unwrap_or(40) / 8).clamp(5, 16) as usize
            };
            let k = Self::key_r4(password, &o, p, id0, r, len, encrypt_metadata);
            if Self::check_user(&k, &u, id0, r) {
                k
            } else {
                let user_pw = Self::user_pw_from_owner(password, &o, r, len);
                Self::key_r4(&user_pw, &o, p, id0, r, len, encrypt_metadata)
            }
        } else {
            let len = if v == 1 {
                5
            } else {
                (enc.get("Length").and_then(|o| o.as_i64()).unwrap_or(40) / 8).clamp(5, 16) as usize
            };
            let user_key = Self::key_r4(b"", &o, p, id0, r, len, encrypt_metadata);
            if Self::check_user(&user_key, &u, id0, r) {
                user_key
            } else {
                // Try the empty owner password: recover the user password from O.
                let user_pw = Self::user_pw_from_owner(b"", &o, r, len);
                let k = Self::key_r4(&user_pw, &o, p, id0, r, len, encrypt_metadata);
                if Self::check_user(&k, &u, id0, r) {
                    k
                } else {
                    // Fall back to the computed key; many broken files still decrypt.
                    user_key
                }
            }
        };
        Some(Decryptor {
            key,
            rev: r,
            stm,
            str_,
            encrypt_metadata,
        })
    }

    fn key_r4(pw: &[u8], o: &[u8], p: i32, id0: &[u8], r: i64, len: usize, em: bool) -> Vec<u8> {
        let mut padded = pw.to_vec();
        padded.truncate(32);
        padded.extend_from_slice(&PAD[..32 - padded.len()]);
        let mut h = Md5::new();
        h.update(&padded);
        h.update(&o[..o.len().min(32)]);
        h.update(p.to_le_bytes());
        h.update(id0);
        if r >= 4 && !em {
            h.update([0xff, 0xff, 0xff, 0xff]);
        }
        let mut k = h.finalize().to_vec();
        if r >= 3 {
            for _ in 0..50 {
                k = Md5::digest(&k[..len]).to_vec();
            }
        }
        k.truncate(len);
        k
    }

    fn check_user(key: &[u8], u: &[u8], id0: &[u8], r: i64) -> bool {
        if u.len() < 16 {
            return false;
        }
        if r == 2 {
            rc4(key, &PAD) == u[..32.min(u.len())]
        } else {
            let mut h = Md5::new();
            h.update(PAD);
            h.update(id0);
            let mut x = rc4(key, &h.finalize());
            for i in 1..=19u8 {
                let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
                x = rc4(&k, &x);
            }
            x[..16] == u[..16]
        }
    }

    fn user_pw_from_owner(owner_pw: &[u8], o: &[u8], r: i64, len: usize) -> Vec<u8> {
        let mut padded = owner_pw.to_vec();
        padded.extend_from_slice(&PAD[..32 - padded.len()]);
        let mut k = Md5::digest(&padded).to_vec();
        if r >= 3 {
            for _ in 0..50 {
                k = Md5::digest(&k).to_vec();
            }
        }
        k.truncate(len);
        let mut x = o[..o.len().min(32)].to_vec();
        if r == 2 {
            x = rc4(&k, &x);
        } else {
            for i in (0..=19u8).rev() {
                let kk: Vec<u8> = k.iter().map(|b| b ^ i).collect();
                x = rc4(&kk, &x);
            }
        }
        x
    }

    fn key_r6(enc: &Dict, o: &[u8], u: &[u8], r: i64, password: &[u8]) -> Option<Vec<u8>> {
        if u.len() < 48 || o.len() < 48 {
            return None;
        }
        let ue = bytes(enc, "UE");
        let oe = bytes(enc, "OE");
        let h = |pw: &[u8], salt: &[u8], ud: &[u8]| -> [u8; 32] {
            if r == 5 {
                let mut s = Sha256::new();
                s.update(pw);
                s.update(salt);
                s.update(ud);
                s.finalize().into()
            } else {
                hash_r6(pw, salt, ud)
            }
        };
        let pw = &password[..password.len().min(127)];
        for cand in [pw, b"".as_slice()] {
            if h(cand, &u[32..40], b"") == u[..32] {
                let k = h(cand, &u[40..48], b"");
                return Some(aes_cbc_decrypt(
                    &k,
                    &[0; 16],
                    &ue[..ue.len().min(32)],
                    false,
                ));
            }
            if h(cand, &o[32..40], &u[..48]) == o[..32] {
                let k = h(cand, &o[40..48], &u[..48]);
                return Some(aes_cbc_decrypt(
                    &k,
                    &[0; 16],
                    &oe[..oe.len().min(32)],
                    false,
                ));
            }
        }
        None
    }

    fn obj_key(&self, num: u32, gn: u16, m: Method) -> Vec<u8> {
        if m == Method::Aes256 || self.rev >= 5 {
            return self.key.clone();
        }
        let mut h = Md5::new();
        h.update(&self.key);
        h.update(&num.to_le_bytes()[..3]);
        h.update(gn.to_le_bytes());
        if m == Method::Aes128 {
            h.update(b"sAlT");
        }
        let mut k = h.finalize().to_vec();
        k.truncate((self.key.len() + 5).min(16));
        k
    }

    fn run(&self, num: u32, gn: u16, m: Method, data: &[u8]) -> Vec<u8> {
        match m {
            Method::None => data.to_vec(),
            Method::Rc4 => rc4(&self.obj_key(num, gn, m), data),
            Method::Aes128 | Method::Aes256 => {
                if data.len() < 32 || !data.len().is_multiple_of(16) {
                    if data.len() == 16 {
                        return Vec::new();
                    }
                    if data.len() < 16 {
                        return data.to_vec();
                    }
                }
                let mut iv = [0u8; 16];
                iv.copy_from_slice(&data[..16]);
                let body = &data[16..data.len() - (data.len() - 16) % 16];
                aes_cbc_decrypt(&self.obj_key(num, gn, m), &iv, body, true)
            }
        }
    }

    pub fn decrypt_stream(&self, num: u32, gn: u16, data: &[u8]) -> Vec<u8> {
        self.run(num, gn, self.stm, data)
    }

    /// Decrypt all strings inside `obj` in place.
    pub fn decrypt_strings(&self, num: u32, gn: u16, obj: &mut Object) {
        match obj {
            Object::String(s) => *s = self.run(num, gn, self.str_, s),
            Object::Array(a) => a.iter_mut().for_each(|o| self.decrypt_strings(num, gn, o)),
            Object::Dict(d) => {
                d.0.iter_mut()
                    .for_each(|(_, o)| self.decrypt_strings(num, gn, o))
            }
            Object::Stream(s) => s
                .dict
                .0
                .iter_mut()
                .for_each(|(_, o)| self.decrypt_strings(num, gn, o)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rc4_vector() {
        assert_eq!(
            rc4(b"Key", b"Plaintext"),
            [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]
        );
    }
}

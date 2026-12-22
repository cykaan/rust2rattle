/// Rattle'da geçici alan daha geniş: kopyalar sabit uzunlukta olur, fazlası sonradan ezilir ya da okunmaz.
#[cfg(feature = "rattle")]
const WIDE: usize = 48;

/// `write`'ın Rattle hâli: hesap aynı, baytlar ham işaretçi yerine dilime yazılır. Döner: yazılan uzunluk.
#[cfg(feature = "rattle")]
fn write<Float>(value: Float, out: &mut [u8; WIDE]) -> usize
where
    Float: FloatTraits,
{
    let bits = value.to_bits();
    let bin_exp = Float::get_exp(bits);
    let bin_sig = Float::get_sig(bits);
    let start = usize::from(Float::is_negative(bits));
    out[0] = b'-';
    let buffer = &mut out[start..];
    let d = &STATIC_DATA;
    let threshold = if Float::NUM_BITS == 64 { d.threshold.get() } else { 10_000_000 };

    let mut dec;
    if bin_exp == 0 {
        if bin_sig == Float::SigType::from(0) {
            buffer[..3].copy_from_slice(b"0.0");
            return start + 3;
        }
        dec = to_decimal::<Float, Float::SigType>(bin_sig, 1, true, d);
        let mut dec_sig =
            dec.sig * 10 + (-i64::from(dec.has_last_digit) & i64::from(dec.last_digit));
        let mut dec_exp = dec.exp;
        while dec_sig < threshold as i64 {
            dec_sig *= 10;
            dec_exp -= 1;
        }
        let q = div10(dec_sig as u64);
        let last_digit = dec_sig - q as i64 * 10;
        dec = ToDecimalResult {
            sig: q as i64,
            exp: dec_exp,
            last_digit: last_digit as u8,
            has_last_digit: last_digit != 0,
        };
    } else {
        dec = to_decimal::<Float, Float::SigType>(
            bin_sig | Float::IMPLICIT_BIT,
            bin_exp,
            bin_sig != Float::SigType::from(0),
            d,
        );
    }
    let mut has_last_digit = dec.has_last_digit;
    let has_extra_digit = dec.sig >= threshold as i64;
    let mut dec_exp = dec.exp + Float::MAX_DIGITS10 as i32 - 2 + i32::from(has_extra_digit);
    if Float::NUM_BITS == 32 && dec.sig < 1_000_000 {
        dec.sig = 10 * dec.sig + (-i64::from(has_last_digit) & i64::from(dec.last_digit));
        has_last_digit = false;
        dec_exp -= 1;
    }

    // Rakamlar: 8 ya da 16 basamak, ardından ek basamak; baştaki 0 (ek basamak yoksa) atlanır.
    let mut digits = [b'0'; 40];
    let sig = dec.sig as u64;
    let (bcd_size, num_digits) = if Float::NUM_BITS == 64 {
        let hi = to_bcd8(sig / 100_000_000);
        let lo = to_bcd8(sig % 100_000_000);
        digits[..8].copy_from_slice(&(hi.bcd + ZEROS).to_ne_bytes());
        digits[8..16].copy_from_slice(&(lo.bcd + ZEROS).to_ne_bytes());
        (16, if sig % 100_000_000 == 0 { hi.len } else { 8 + lo.len })
    } else {
        let all = to_bcd8(sig);
        digits[..8].copy_from_slice(&(all.bcd + ZEROS).to_ne_bytes());
        (8, all.len)
    };
    // Kullanılmıyorsa da `0` olmalı: 1234e7'deki dolgu buradan gelir.
    if has_last_digit {
        digits[bcd_size] = b'0' + dec.last_digit;
    }
    let from = usize::from(!has_extra_digit);
    let length = if has_last_digit { bcd_size + 1 } else { num_digits } - from;
    let digits = &digits[from..from + 39];
    let copy = |to: &mut [u8], from: &[u8]| to[..17].copy_from_slice(&from[..17]);

    if Float::FIXED_DEC_EXP.contains(&dec_exp) {
        if length as i32 - 1 <= dec_exp {
            // 1234e7 -> 12340000000.0
            let whole = dec_exp as usize + 1;
            copy(buffer, digits);
            buffer[whole] = b'.';
            buffer[whole + 1] = b'0';
            return start + whole + 2;
        } else if 0 <= dec_exp {
            // 1234e-2 -> 12.34
            let whole = dec_exp as usize + 1;
            copy(buffer, digits);
            buffer[whole] = b'.';
            copy(&mut buffer[whole + 1..], &digits[whole..]);
            return start + length + 1;
        }
        // 1234e-6 -> 0.001234
        let zeros = (1 - dec_exp) as usize;
        buffer[..8].copy_from_slice(b"0.000000");
        copy(&mut buffer[zeros..], digits);
        return start + zeros + length;
    }

    // 1234e30 -> 1.234e33
    buffer[0] = digits[0];
    let mut at = 1;
    if length > 1 {
        buffer[1] = b'.';
        copy(&mut buffer[2..], &digits[1..]);
        at = length + 1;
    }
    buffer[at] = b'e';
    buffer[at + 1] = if dec_exp >= 0 { b'+' } else { b'-' };
    at += 2;
    let e = dec_exp.unsigned_abs();
    if e >= 100 {
        buffer[at] = b'0' + (e / 100) as u8;
        at += 1;
    }
    if e >= 10 {
        buffer[at] = b'0' + (e / 10 % 10) as u8;
        at += 1;
    }
    buffer[at] = b'0' + (e % 10) as u8;
    start + at + 1
}


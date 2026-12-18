
#![allow(dead_code)]

pub const BYTE_NUMBIT: i32 = 8;

#[inline]
pub fn bit2byte(a: i64) -> i64 {
    (a + BYTE_NUMBIT as i64 - 1) / BYTE_NUMBIT as i64
}


pub const LEN_SE_ID: i32 = 3;
pub const LEN_TAG: i32 = 4;
pub const LEN_GLOB_GAIN: i32 = 8;
pub const LEN_COM_WIN: i32 = 1;
pub const LEN_ICS_RESERV: i32 = 1;
pub const LEN_WIN_SEQ: i32 = 2;
pub const LEN_WIN_SH: i32 = 1;
pub const LEN_MAX_SFBL: i32 = 6;
pub const LEN_MAX_SFBS: i32 = 4;
pub const LEN_PRED_PRES: i32 = 1;
pub const LEN_MASK_PRES: i32 = 2;
pub const LEN_MASK: i32 = 1;
pub const LEN_PULSE_PRES: i32 = 1;

pub const LEN_TNS_PRES: i32 = 1;
pub const LEN_TNS_NFILTL: i32 = 2;
pub const LEN_TNS_NFILTS: i32 = 1;
pub const LEN_TNS_COEFF_RES: i32 = 1;
pub const LEN_TNS_LENGTHL: i32 = 6;
pub const LEN_TNS_LENGTHS: i32 = 4;
pub const LEN_TNS_ORDERL: i32 = 5;
pub const LEN_TNS_ORDERS: i32 = 3;
pub const LEN_TNS_DIRECTION: i32 = 1;
pub const LEN_TNS_COMPRESS: i32 = 1;
pub const LEN_GAIN_PRES: i32 = 1;

pub const LEN_F_CNT: i32 = 4;
pub const LEN_BYTE: i32 = 8;


pub const ID_SCE: u64 = 0;
pub const ID_CPE: u64 = 1;
pub const ID_LFE: u64 = 3;
pub const ID_FIL: u64 = 6;
pub const ID_END: u64 = 7;

pub struct BitStream<'a> {
    pub data: &'a mut [u8],
    pub num_bit: i64,
    pub current_bit: i64,
}

impl<'a> BitStream<'a> {
    pub fn open(buffer: &'a mut [u8]) -> Self {
        buffer.fill(0);
        Self {
            data: buffer,
            num_bit: 0,
            current_bit: 0,
        }
    }

    #[inline]
    pub fn size(&self) -> usize {
        self.data.len()
    }

    pub fn close(self) -> usize {
        bit2byte(self.num_bit) as usize
    }

    #[inline]
    pub fn num_bits(&self) -> i64 {
        self.num_bit
    }

    pub fn put_bit(&mut self, mut data: u64, mut num_bit: i32) {
        if num_bit == 0 {
            return;
        }

        let current_bit = self.current_bit as usize;
        let bit_offset = current_bit & 7;
        let mut byte_idx = current_bit >> 3;

        self.current_bit += num_bit as i64;
        self.num_bit = self.current_bit;

        data &= (1u64 << num_bit) - 1;

        if bit_offset + num_bit as usize <= 8 {
            if bit_offset == 0 {
                self.data[byte_idx] = 0;
            }
            let shift = 8 - bit_offset - num_bit as usize;
            self.data[byte_idx] |= (data << shift) as u8;
        } else {
            let first_bits = 8 - bit_offset;
            if bit_offset == 0 {
                self.data[byte_idx] = 0;
            }
            self.data[byte_idx] |= (data >> (num_bit as usize - first_bits)) as u8;
            byte_idx += 1;
            num_bit -= first_bits as i32;

            while num_bit >= 8 {
                self.data[byte_idx] = ((data >> (num_bit - 8)) & 0xFF) as u8;
                byte_idx += 1;
                num_bit -= 8;
            }

            if num_bit > 0 {
                let shift = 8 - num_bit as usize;
                self.data[byte_idx] = ((data & ((1u64 << num_bit) - 1)) << shift) as u8;
            }
        }
    }

    pub fn byte_align_write(&mut self) -> i32 {
        let len = self.num_bit;
        let j = ((8 - (len % 8)) % 8) as i32;
        for _ in 0..j {
            self.put_bit(0, 1);
        }
        j
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_bit_msb_first_single_byte() {
        let mut buf = [0u8; 4];
        let mut bs = BitStream::open(&mut buf);
        bs.put_bit(0b1, 1); // bit 7
        bs.put_bit(0b01, 2); // bits 5-6 = 01
        bs.put_bit(0b1, 1); // bit 4
        bs.put_bit(0b1010, 4); // bits 0-3
        assert_eq!(bs.num_bit, 8);
        assert_eq!(bs.data[0], 0b1_01_1_1010);
    }

    #[test]
    fn put_bit_spans_bytes() {
        let mut buf = [0u8; 4];
        let mut bs = BitStream::open(&mut buf);
        bs.put_bit(0xFFFF, 12); // syncword: high 12 bits == 1111_1111_1111
        assert_eq!(bs.data[0], 0xFF);
        assert_eq!(bs.data[1] & 0xF0, 0xF0);
        assert_eq!(bs.num_bit, 12);
    }

    #[test]
    fn put_bit_long_value_split_across_3_bytes() {
        let mut buf = [0u8; 8];
        let mut bs = BitStream::open(&mut buf);
        bs.put_bit(0xA, 4); // 0b1010 in upper nibble of buf[0]
        bs.put_bit(0xBEEF, 16);
        assert_eq!(bs.data[0], 0xAB);
        assert_eq!(bs.data[1], 0xEE);
        assert_eq!(bs.data[2], 0xF0);
        assert_eq!(bs.num_bit, 20);
    }

    #[test]
    fn close_rounds_up_to_byte() {
        let mut buf = [0u8; 4];
        let mut bs = BitStream::open(&mut buf);
        bs.put_bit(0b101, 3);
        assert_eq!(bs.close(), 1);

        let mut buf2 = [0u8; 4];
        let mut bs2 = BitStream::open(&mut buf2);
        bs2.put_bit(0xFF, 8);
        bs2.put_bit(0b1, 1);
        assert_eq!(bs2.close(), 2);
    }

    #[test]
    fn byte_align_pads_to_byte_boundary() {
        let mut buf = [0u8; 4];
        let mut bs = BitStream::open(&mut buf);
        bs.put_bit(0xF, 4);
        let padded = bs.byte_align_write();
        assert_eq!(padded, 4);
        assert_eq!(bs.num_bit, 8);
        assert_eq!(bs.data[0] & 0x0F, 0); // padding is zero bits
    }
}

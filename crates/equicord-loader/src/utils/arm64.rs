#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ins {
    Adrp {
        rd: u8,
        page: usize,
    },
    Adr {
        rd: u8,
        target: usize,
    },
    Add {
        rd: u8,
        rn: u8,
        imm: i64,
        flags: bool,
    },
    Load {
        rt: u8,
        rn: u8,
        offset: usize,
        size: u8,
    },
    Store {
        rt: u8,
        rn: u8,
        offset: usize,
        size: u8,
    },
    LoadPair {
        rt: u8,
        rt2: u8,
        rn: u8,
        offset: i64,
        size: u8,
    },
    StorePair {
        rt: u8,
        rt2: u8,
        rn: u8,
        offset: i64,
        size: u8,
    },
    Mov {
        rd: u8,
        imm: u64,
    },
    And {
        rd: u8,
        rn: u8,
        imm: u64,
    },
    Movk {
        rd: u8,
        imm: u16,
        shift: u8,
    },
    Bl(usize),
    B(usize),
    BCond {
        cond: u8,
        target: usize,
    },
    Cbz {
        rt: u8,
        nonzero: bool,
        target: usize,
    },
    Tbz {
        rt: u8,
        bit: u8,
        nonzero: bool,
        target: usize,
    },
    Ret,
    Other,
}

fn signed(value: u32, bits: u32) -> i64 {
    ((value as i64) << (64 - bits)) >> (64 - bits)
}

pub fn decode(word: u32, pc: usize) -> Ins {
    let reg = |at: u32| (word >> at & 31) as u8;
    let relative = |at: u32, bits: u32| pc.wrapping_add((signed(word >> at & ((1 << bits) - 1), bits) * 4) as usize);
    let wide = word >> 31 == 1;
    match word {
        _ if word & 0x1F00_0000 == 0x1000_0000 => {
            let imm = signed((word >> 3 & 0x1F_FFFC) | (word >> 29 & 3), 21);
            if wide {
                Ins::Adrp {
                    rd: reg(0),
                    page: (pc & !0xfff).wrapping_add((imm << 12) as usize),
                }
            } else {
                Ins::Adr {
                    rd: reg(0),
                    target: pc.wrapping_add(imm as usize),
                }
            }
        }
        _ if word & 0x1F80_0000 == 0x1100_0000 => {
            let imm = ((word >> 10 & 0xfff) as i64) << (12 * (word >> 22 & 1));
            Ins::Add {
                rd: reg(0),
                rn: reg(5),
                imm: if word >> 30 & 1 == 1 { -imm } else { imm },
                flags: word >> 29 & 1 == 1,
            }
        }
        _ if word & 0x3F00_0000 == 0x3900_0000 && word >> 22 != 0x3E6 => {
            let (rt, rn, size) = (reg(0), reg(5), (word >> 30) as u8);
            let offset = ((word >> 10 & 0xfff) as usize) << size;
            if word >> 22 & 3 == 0 {
                Ins::Store {
                    rt,
                    rn,
                    offset,
                    size: 1 << size,
                }
            } else {
                Ins::Load {
                    rt,
                    rn,
                    offset,
                    size: 1 << size,
                }
            }
        }
        _ if word & 0x3E00_0000 == 0x2800_0000 && word >> 23 & 3 != 0 && word >> 30 != 3 => {
            let size = if word >> 31 == 1 { 8 } else { 4 };
            let (rt, rt2, rn) = (reg(0), reg(10), reg(5));
            let offset = signed(word >> 15 & 0x7f, 7) * size;
            if word >> 22 & 1 == 1 {
                Ins::LoadPair {
                    rt,
                    rt2,
                    rn,
                    offset,
                    size: size as u8,
                }
            } else {
                Ins::StorePair {
                    rt,
                    rt2,
                    rn,
                    offset,
                    size: size as u8,
                }
            }
        }
        _ if word & 0x1F80_0000 == 0x1280_0000 && word >> 29 & 3 != 1 => {
            let shift = 16 * (word >> 21 & 3);
            let imm = word >> 5 & 0xffff;
            match word >> 29 & 3 {
                3 => Ins::Movk {
                    rd: reg(0),
                    imm: imm as u16,
                    shift: shift as u8,
                },
                op => {
                    let value = (imm as u64) << shift;
                    let value = if op == 0 { !value } else { value };
                    Ins::Mov {
                        rd: reg(0),
                        imm: if wide { value } else { value & 0xffff_ffff },
                    }
                }
            }
        }
        _ if word & 0x7F80_03E0 == 0x3200_03E0 || word & 0x7F80_0000 == 0x1200_0000 => {
            let (n, immr, imms) = (word >> 22 & 1, word >> 16 & 63, word >> 10 & 63);
            let combined = n << 6 | (!imms & 63);
            if combined == 0 || (!wide && n == 1) {
                return Ins::Other;
            }
            let esize = 1u32 << (31 - combined.leading_zeros());
            let (s, r) = (imms & (esize - 1), immr & (esize - 1));
            if s == esize - 1 {
                return Ins::Other;
            }
            let mask = if esize == 64 { u64::MAX } else { (1 << esize) - 1 };
            let ones = (1u64 << (s + 1)) - 1;
            let mut imm = (ones >> r | ones << ((esize - r) % 64)) & mask;
            let mut width = esize;
            while width < 64 {
                imm |= imm << width;
                width *= 2;
            }
            let imm = if wide { imm } else { imm & 0xffff_ffff };
            if word >> 29 & 3 == 0 {
                Ins::And {
                    rd: reg(0),
                    rn: reg(5),
                    imm,
                }
            } else {
                Ins::Mov { rd: reg(0), imm }
            }
        }
        _ if word & 0x7C00_0000 == 0x1400_0000 => {
            if wide {
                Ins::Bl(relative(0, 26))
            } else {
                Ins::B(relative(0, 26))
            }
        }
        _ if word & 0xFF00_0010 == 0x5400_0000 => Ins::BCond {
            cond: (word & 15) as u8,
            target: relative(5, 19),
        },
        _ if word & 0x7E00_0000 == 0x3400_0000 => Ins::Cbz {
            rt: reg(0),
            nonzero: word >> 24 & 1 == 1,
            target: relative(5, 19),
        },
        _ if word & 0x7E00_0000 == 0x3600_0000 => Ins::Tbz {
            rt: reg(0),
            bit: (word >> 26 & 32 | word >> 19 & 31) as u8,
            nonzero: word >> 24 & 1 == 1,
            target: relative(5, 14),
        },
        _ if word & 0xFFFF_FC1F == 0xD65F_0000 => Ins::Ret,
        _ => Ins::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, Ins};

    #[test]
    fn decodes_operands() {
        let pc = 0x1_0000_1234;
        for (word, expected) in [
            (
                0xb0000008,
                Ins::Adrp {
                    rd: 8,
                    page: 0x1_0000_2000,
                },
            ),
            (0x10000040, Ins::Adr { rd: 0, target: pc + 8 }),
            (
                0x91004108,
                Ins::Add {
                    rd: 8,
                    rn: 8,
                    imm: 0x10,
                    flags: false,
                },
            ),
            (
                0xd10043ff,
                Ins::Add {
                    rd: 31,
                    rn: 31,
                    imm: -0x10,
                    flags: false,
                },
            ),
            (
                0xf100091f,
                Ins::Add {
                    rd: 31,
                    rn: 8,
                    imm: -2,
                    flags: true,
                },
            ),
            (
                0xf9400500,
                Ins::Load {
                    rt: 0,
                    rn: 8,
                    offset: 8,
                    size: 8,
                },
            ),
            (
                0x39404100,
                Ins::Load {
                    rt: 0,
                    rn: 8,
                    offset: 0x10,
                    size: 1,
                },
            ),
            (
                0x79000500,
                Ins::Store {
                    rt: 0,
                    rn: 8,
                    offset: 2,
                    size: 2,
                },
            ),
            (
                0xa9bf7bfd,
                Ins::StorePair {
                    rt: 29,
                    rt2: 30,
                    rn: 31,
                    offset: -0x10,
                    size: 8,
                },
            ),
            (
                0xa8c17bfd,
                Ins::LoadPair {
                    rt: 29,
                    rt2: 30,
                    rn: 31,
                    offset: 0x10,
                    size: 8,
                },
            ),
            (0xd2800540, Ins::Mov { rd: 0, imm: 0x2a }),
            (
                0x12800000,
                Ins::Mov {
                    rd: 0,
                    imm: 0xffff_ffff,
                },
            ),
            (
                0xf2a00020,
                Ins::Movk {
                    rd: 0,
                    imm: 1,
                    shift: 16,
                },
            ),
            (
                0xb200c3e0,
                Ins::Mov {
                    rd: 0,
                    imm: 0x0101_0101_0101_0101,
                },
            ),
            (
                0x12001c08,
                Ins::And {
                    rd: 8,
                    rn: 0,
                    imm: 0xff,
                },
            ),
            (0x94000002, Ins::Bl(pc + 8)),
            (0x17ffffff, Ins::B(pc - 4)),
            (
                0x54000041,
                Ins::BCond {
                    cond: 1,
                    target: pc + 8,
                },
            ),
            (
                0xb5000040,
                Ins::Cbz {
                    rt: 0,
                    nonzero: true,
                    target: pc + 8,
                },
            ),
            (
                0x36180040,
                Ins::Tbz {
                    rt: 0,
                    bit: 3,
                    nonzero: false,
                    target: pc + 8,
                },
            ),
            (0xd65f03c0, Ins::Ret),
            (0xd503201f, Ins::Other),
        ] {
            assert_eq!(decode(word, pc), expected, "{word:#010x}");
        }
    }
}

-- Copyright 2026 Liam Harris
-- SPDX-License-Identifier: Apache-2.0
module

public section

namespace A64

/-! The instruction forms of this cut: 64-bit A64, user mode. Register
fields are X0..X31. Immediates are held as `Nat` in their encoded range:
constructors are built by `decode`, or by tests with in-range values;
`encode` masks whatever it places. -/

/-- One A64 instruction. A `size` is the logarithm of a width in bytes: 0 is a byte, 1 a halfword, 2 a
word, 3 a doubleword. -/
inductive Instr
  /-- `ADD Xd|SP, Xn|SP, #imm12` (no shift): 31 is SP in both fields. `MOV`
  to or from SP is this form with `imm12 = 0`. -/
  | addImm (rd rn : Fin 32) (imm12 : Nat)
  /-- `SUB Xd|SP, Xn|SP, #imm12` (no shift): 31 is SP in both fields. -/
  | subImm (rd rn : Fin 32) (imm12 : Nat)
  /-- `ADD Xrd, Xrn, Xrm, LSL #amt`. -/
  | addReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `SUB Xrd, Xrn, Xrm, LSL #amt`. -/
  | subReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `MOVZ Xrd, #imm16, LSL #(hw * 16)`. -/
  | movZ (rd : Fin 32) (imm16 : Nat) (hw : Fin 4)
  /-- `MOVK Xrd, #imm16, LSL #(hw * 16)`. -/
  | movK (rd : Fin 32) (imm16 : Nat) (hw : Fin 4)
  /-- `LDR Xt, [Xn|SP, #imm12 * 8]`: 31 is XZR as `rt` and SP as `rn`. -/
  | ldr (rt rn : Fin 32) (imm12 : Nat)
  /-- `STR Xt, [Xn|SP, #imm12 * 8]`: 31 is XZR as `rt` and SP as `rn`. -/
  | str (rt rn : Fin 32) (imm12 : Nat)
  /-- `B`, PC-relative, target `PC + imm26 * 4` with imm26 signed. -/
  | b (imm26 : Nat)
  /-- `BL`, PC-relative, target `PC + imm26 * 4` with imm26 signed;
  the return address `PC + 4` goes to X30. -/
  | bl (imm26 : Nat)
  /-- `RET Xrn`: branch to the address in `Xrn`. -/
  | ret (rn : Fin 32)
  /-- `ADDS Xd, Xn|SP, #imm12` (no shift); sets NZCV. 31 is SP as `rn` and
  XZR as `rd`. `CMN Xn, #imm` is
  this form with `rd = 31`. -/
  | addsImm (rd rn : Fin 32) (imm12 : Nat)
  /-- `SUBS Xd, Xn|SP, #imm12` (no shift); sets NZCV. 31 is SP as `rn` and
  XZR as `rd`. `CMP Xn, #imm` is
  this form with `rd = 31`. -/
  | subsImm (rd rn : Fin 32) (imm12 : Nat)
  /-- `ADDS Xrd, Xrn, Xrm, LSL #amt`; sets NZCV. -/
  | addsReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `SUBS Xrd, Xrn, Xrm, LSL #amt`; sets NZCV. `CMP Xn, Xm` is this
  form with `rd = 31`. -/
  | subsReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `AND Xrd, Xrn, Xrm, LSL #amt`. -/
  | andReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `ORR Xrd, Xrn, Xrm, LSL #amt`. `MOV Xd, Xm` is this form with
  `rn = 31` and `amt = 0`. -/
  | orrReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `EOR Xrd, Xrn, Xrm, LSL #amt`. -/
  | eorReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `ANDS Xrd, Xrn, Xrm, LSL #amt`; sets N and Z from the result and
  clears C and V. `TST Xn, Xm` is this form with `rd = 31`. -/
  | andsReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `B.cond`, target `PC + imm19 * 4` with imm19 signed, taken when
  `cond` holds of NZCV (`condHolds`). -/
  | bCond (cond : Fin 16) (imm19 : Nat)
  /-- `CBZ Xt`, target `PC + imm19 * 4` with imm19 signed, taken when
  `Xt` is zero. -/
  | cbz (rt : Fin 32) (imm19 : Nat)
  /-- `CBNZ Xt`: as `CBZ`, taken when `Xt` is not zero. -/
  | cbnz (rt : Fin 32) (imm19 : Nat)
  /-- `ADD Xd|SP, Xn|SP, Rm, <extend> #amt`, extended register: `Rm` is
  extended by `option` (`extendReg`) and shifted left by `amt` (0 to 4).
  31 is SP as `rd` and `rn`, XZR as `rm`. -/
  | addExt (rd rn rm : Fin 32) (option : Fin 8) (amt : Nat)
  /-- `SUB Xd|SP, Xn|SP, Rm, <extend> #amt`, as `addExt`. -/
  | subExt (rd rn rm : Fin 32) (option : Fin 8) (amt : Nat)
  /-- `ADDS Xd, Xn|SP, Rm, <extend> #amt`; sets NZCV. 31 is XZR as `rd`.
  `CMN` is this form with `rd = 31`. -/
  | addsExt (rd rn rm : Fin 32) (option : Fin 8) (amt : Nat)
  /-- `SUBS Xd, Xn|SP, Rm, <extend> #amt`; sets NZCV. 31 is XZR as `rd`.
  `CMP` is this form with `rd = 31`. -/
  | subsExt (rd rn rm : Fin 32) (option : Fin 8) (amt : Nat)
  /-- `TBZ Rt, #bit`, target `PC + imm14 * 4` with imm14 signed, taken when
  bit `bit` of `Xt` is zero. Assemblers write `Wt` when `bit < 32`; it is
  the same register. 31 is XZR. -/
  | tbz (rt : Fin 32) (bit : Fin 64) (imm14 : Nat)
  /-- `TBNZ Rt, #bit`: as `TBZ`, taken when the bit is one. -/
  | tbnz (rt : Fin 32) (bit : Fin 64) (imm14 : Nat)
  /-- `AND Xd|SP, Xn, #mask`, logical immediate: the mask is `bitMask n immr
  imms` (`Decode.lean`), and words whose fields name no mask do not decode.
  31 is SP as `rd` and XZR as `rn`. -/
  | andImm (rd rn : Fin 32) (n : Fin 2) (immr imms : Fin 64)
  /-- `ORR Xd|SP, Xn, #mask`, as `andImm`. `MOV Xd, #mask` is this form with
  `rn = 31`. -/
  | orrImm (rd rn : Fin 32) (n : Fin 2) (immr imms : Fin 64)
  /-- `EOR Xd|SP, Xn, #mask`, as `andImm`. -/
  | eorImm (rd rn : Fin 32) (n : Fin 2) (immr imms : Fin 64)
  /-- `ANDS Xd, Xn, #mask`: as `andImm`, but 31 is XZR as `rd`; sets N and Z
  from the result and clears C and V. `TST Xn, #mask` is this form with
  `rd = 31`. -/
  | andsImm (rd rn : Fin 32) (n : Fin 2) (immr imms : Fin 64)
  /-- `STP Xt, Xt2, [Xn|SP, #imm7 * 8]` and its indexed forms, by `idx`:
  1 is post-index (`[Xn], #off`), 2 signed offset, 3 pre-index
  (`[Xn, #off]!`). imm7 is signed. 31 is XZR as `rt` and `rt2`, SP as
  `rn`. -/
  | stp (rt rt2 rn : Fin 32) (idx : Fin 4) (imm7 : Nat)
  /-- `LDP Xt, Xt2, [Xn|SP, #imm7 * 8]` and its indexed forms, as `stp`. -/
  | ldp (rt rt2 rn : Fin 32) (idx : Fin 4) (imm7 : Nat)
  /-- `MOVN Xrd, #imm16, LSL #(hw * 16)`: the complement of what `MOVZ` gives. -/
  | movN (rd : Fin 32) (imm16 : Nat) (hw : Fin 4)
  /-- `ADD Xd|SP, Xn|SP, #imm12, LSL #12`, as `addImm`. -/
  | addImmHigh (rd rn : Fin 32) (imm12 : Nat)
  /-- `SUB Xd|SP, Xn|SP, #imm12, LSL #12`, as `subImm`. -/
  | subImmHigh (rd rn : Fin 32) (imm12 : Nat)
  /-- `ADR Xd`: PC + imm21, with imm21 signed and in bytes. -/
  | adr (rd : Fin 32) (imm21 : Nat)
  /-- `ADC Xd, Xn, Xm`: the sum with C. -/
  | adc (rd rn rm : Fin 32)
  /-- `ADCS Xd, Xn, Xm`: as `adc`; sets NZCV. -/
  | adcs (rd rn rm : Fin 32)
  /-- `SBC Xd, Xn, Xm`: `Xn + ~Xm + C`. -/
  | sbc (rd rn rm : Fin 32)
  /-- `SBCS Xd, Xn, Xm`: as `sbc`; sets NZCV. -/
  | sbcs (rd rn rm : Fin 32)
  /-- `ORN Xd, Xn, Xm, LSL #amt`. `MVN Xd, Xm` is this form with `rn = 31` and `amt = 0`. -/
  | ornReg (rd rn rm : Fin 32) (amt : Nat)
  /-- `LSLV Xd, Xn, Xm`: shifts by the low 6 bits of `Xm`, as the next three. -/
  | lslv (rd rn rm : Fin 32)
  /-- `LSRV Xd, Xn, Xm`. -/
  | lsrv (rd rn rm : Fin 32)
  /-- `ASRV Xd, Xn, Xm`. -/
  | asrv (rd rn rm : Fin 32)
  /-- `RORV Xd, Xn, Xm`. -/
  | rorv (rd rn rm : Fin 32)
  /-- `RORV Wd, Wn, Wm`: rotates 32 bits by the low 5 bits of `Wm`, and clears the upper half of `Xd`. -/
  | rorvW (rd rn rm : Fin 32)
  /-- `UBFM Xd, Xn, #immr, #imms` (`bitfield`): `LSL` and `LSR` by a constant, `UXTB` and kin. -/
  | ubfm (rd rn : Fin 32) (immr imms : Fin 64)
  /-- `SBFM Xd, Xn, #immr, #imms`: `ASR` by a constant, `SXTB` and kin. -/
  | sbfm (rd rn : Fin 32) (immr imms : Fin 64)
  /-- `MADD Xd, Xn, Xm, Xa`: `Xa + Xn * Xm`. `MUL` is this form with `ra = 31`. -/
  | madd (rd rn rm ra : Fin 32)
  /-- `MSUB Xd, Xn, Xm, Xa`: `Xa - Xn * Xm`. -/
  | msub (rd rn rm ra : Fin 32)
  /-- `UMULH Xd, Xn, Xm`: the upper half of the unsigned product. -/
  | umulh (rd rn rm : Fin 32)
  /-- `SMULH Xd, Xn, Xm`: the upper half of the signed product. -/
  | smulh (rd rn rm : Fin 32)
  /-- `UDIV Xd, Xn, Xm`; a division by zero gives zero. -/
  | udiv (rd rn rm : Fin 32)
  /-- `SDIV Xd, Xn, Xm`, rounded toward zero; a division by zero gives zero. -/
  | sdiv (rd rn rm : Fin 32)
  /-- `CLZ Xd, Xn`: the number of zero bits above the highest one. -/
  | clz (rd rn : Fin 32)
  /-- `RBIT Xd, Xn`: the bits in the other order. -/
  | rbit (rd rn : Fin 32)
  /-- `REV Xd, Xn`: the bytes in the other order. -/
  | rev (rd rn : Fin 32)
  /-- `REV Wd, Wn`: the low four bytes in the other order; clears the upper half of `Xd`. -/
  | revW (rd rn : Fin 32)
  /-- `REV16 Wd, Wn`: the two bytes of each of the low two halfwords swapped; clears the upper half. -/
  | rev16W (rd rn : Fin 32)
  /-- `CSEL Xd, Xn, Xm, cond`: `Xn` when `cond` holds, otherwise `Xm`. -/
  | csel (rd rn rm : Fin 32) (cond : Fin 16)
  /-- `CSINC Xd, Xn, Xm, cond`: `Xn` when `cond` holds, otherwise `Xm + 1`. `CSET` is this form with
  `rn = rm = 31` and the opposite condition. -/
  | csinc (rd rn rm : Fin 32) (cond : Fin 16)
  /-- `LDRB`, `LDRH` and `LDR Wt`, `[Xn|SP, #imm12 * 2^size]`: fills the rest of `Xt` with zeros. -/
  | ldrPart (size : Fin 3) (rt rn : Fin 32) (imm12 : Nat)
  /-- `STRB`, `STRH` and `STR Wt`, `[Xn|SP, #imm12 * 2^size]`. -/
  | strPart (size : Fin 3) (rt rn : Fin 32) (imm12 : Nat)
  /-- `LDUR` of any width, `[Xn|SP, #imm9]` with imm9 signed and in bytes. -/
  | ldur (size : Fin 4) (rt rn : Fin 32) (imm9 : Nat)
  /-- `STUR` of any width, as `ldur`. -/
  | stur (size : Fin 4) (rt rn : Fin 32) (imm9 : Nat)
  /-- `LDAR` of any width, `[Xn|SP]`. On one thread it is a plain load, and the address is aligned. -/
  | ldar (size : Fin 4) (rt rn : Fin 32)
  /-- `STLR` of any width, `[Xn|SP]`, as `ldar`. -/
  | stlr (size : Fin 4) (rt rn : Fin 32)
  /-- `SWPAL Xs, Xt, [Xn|SP]` of any width: `Xs` to memory, and what was there to `Xt`. This and the
  next nine read and write in one step, which one thread can't see; the address is aligned. -/
  | swpal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDADDAL`: as `swpal`, but the sum with `Xs` goes to memory. -/
  | ldaddal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDCLRAL`: clears the bits that `Xs` has. -/
  | ldclral (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDEORAL`: flips the bits that `Xs` has. -/
  | ldeoral (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDSETAL`: sets the bits that `Xs` has. -/
  | ldsetal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDSMAXAL`: the larger as signed numbers of the width. -/
  | ldsmaxal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDSMINAL`: the smaller as signed numbers. -/
  | ldsminal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDUMAXAL`: the larger as unsigned numbers. -/
  | ldumaxal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `LDUMINAL`: the smaller as unsigned numbers. -/
  | lduminal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `CASAL Xs, Xt, [Xn|SP]` of any width: `Xt` to memory if `Xs` is what is there; what was there goes
  to `Xs`. -/
  | casal (size : Fin 4) (rs rt rn : Fin 32)
  /-- `BR Xrn`: branch to the address in `Xrn`. -/
  | br (rn : Fin 32)
  /-- `BLR Xrn`: as `br`; the return address `PC + 4` goes to X30. -/
  | blr (rn : Fin 32)
  /-- `NOP`. -/
  | nop
  /-- `YIELD`: a hint to the processor, without effect on the state. -/
  | yield
  /-- `DMB ISH`: orders memory accesses for other threads, without effect on the state. -/
  | dmbIsh
  deriving DecidableEq

end A64

end -- public section

-- SPDX-License-Identifier: Apache-2.0
import A64

/-! Replay the text captured by ../hardware/record.c. No native code is run
by this test. Each row starts from a fresh machine state. -/

namespace A64Test.Hardware
open A64

private abbrev Check := Except String

private def hex (width : Nat) (s : String) : Check Nat := do
  unless s.length == width do throw s!"expected hex width {width}, got '{s}'"
  let mut n := 0
  for c in s.toList do
    if c.isDigit then n := n * 16 + (c.toNat - '0'.toNat)
    else if 'a' ≤ c && c ≤ 'f' then n := n * 16 + (c.toNat - 'a'.toNat + 10)
    else throw s!"bad hex digit in '{s}'"
  return n

-- Only registers touched by the test or changed by the hardware are printed.
-- Unlisted GPRs start at zero. SP starts at DEFAULT_SP in record.c.
private def registers (s : String) : Check (List (String × Nat)) := do
  let mut fields : List (String × Nat) := []
  for field in s.splitOn " " do
    let [name, value] := field.splitOn "=" | throw s!"bad register field '{field}'"
    if fields.any (fun p => p.1 == name) then throw s!"duplicate {name}"
    unless ["nzcv", "sp", "pc"].contains name do
      let some i := (name.drop 1).toString.toNat? | throw s!"unknown register {name}"
      unless name == s!"x{i}" && i < 31 do throw s!"unknown register {name}"
    let n ← hex (if name == "nzcv" then 1 else 16) value
    fields := (name, n) :: fields
  for name in ["nzcv", "pc"] do
    unless fields.any (fun p => p.1 == name) do throw s!"missing {name}"
  return fields

private def get (regs : List (String × Nat)) (name : String) : Nat :=
  (regs.lookup name).getD (if name == "sp" then 0x300000001080 else 0)

-- The model indexes 64-bit words by byte address. All accesses in this
-- subset are aligned and stay in the same 256-byte window.
private def base : Nat := 0x300000001000

private def memory (s : String) : Check (Array Word) := do
  unless s.length == 512 do throw "expected 256 bytes of memory"
  let mut words := #[]
  for i in [:32] do
    let mut word := 0
    for j in [:8] do
      let byte ← hex 2 ((s.drop (16 * i + 2 * j)).take 2).toString
      word := word + byte * 256 ^ j
    words := words.push (BitVec.ofNat 64 word)
  return words

private def showHex (n : Nat) : String := "0x" ++ String.ofList (Nat.toDigits 16 n)

private def compareValue (name : String) (expected actual : Nat) : Check Unit := do
  unless expected == actual do
    throw s!"{name} expected {showHex expected}, got {showHex actual}"

private def replay (line : String) : Check Unit := do
  let [_, kind, _, _, word, input, memIn, output, memOut, "ok"] := line.splitOn "\t"
    | throw "expected ten fields ending in ok"
  let insn ← hex 8 word
  let before ← registers input
  let after ← registers output
  for (name, _) in before do
    unless (after.lookup name).isSome do throw s!"missing output {name}"
  let (initial, expected) ← match kind, memIn, memOut with
    | "memory", _, _ => do
      let ["300000001000", bytes] := memIn.splitOn ":" | throw "bad memory window"
      pure (← memory bytes, ← memory memOut)
    | "integer", "-", "-" | "control", "-", "-" => pure (#[], #[])
    | _, _, _ => throw "unexpected class or memory fields"
  let pc := get before "pc"
  unless pc == 0x200000000800 do throw "wrong initial PC"
  let f := get before "nzcv"
  let state : State := {
    regs := fun i => BitVec.ofNat 64 (get before s!"x{i.val}")
    sp := BitVec.ofNat 64 (get before "sp")
    pc := BitVec.ofNat 64 pc
    code := fun a => if a == pc then some (BitVec.ofNat 32 insn) else none
    mem := fun a => if a ≥ base && a % 8 == 0 then initial[(a - base) / 8]? else none
    flags := ⟨f.testBit 3, f.testBit 2, f.testBit 1, f.testBit 0⟩ }
  let some result := step state | throw s!"fetch or decode failed for {word}"
  for i in [:31] do
    compareValue s!"x{i}" (get after s!"x{i}") (result.regs (Fin.ofNat 32 i)).toNat
  compareValue "sp" (get after "sp") result.sp.toNat
  compareValue "pc" (get after "pc") result.pc.toNat
  let ⟨n, z, c, v⟩ := result.flags
  compareValue "nzcv" (get after "nzcv") (8 * n.toNat + 4 * z.toNat + 2 * c.toNat + v.toNat)
  for i in [:expected.size] do
    let addr := base + 8 * i
    let some actual := result.mem addr | throw s!"unmapped memory at {showHex addr}"
    compareValue s!"memory at {showHex addr}" expected[i]!.toNat actual.toNat

private def checkAll (text : String) : Check Unit := do
  let mut ids := []
  for line in text.splitOn "\n" do
    if line.isEmpty then continue
    let id := (line.splitOn "\t").headD ""
    if id.isEmpty || ids.contains id then throw s!"empty or duplicate case ID '{id}'"
    ids := id :: ids
    if let .error msg := replay line then throw s!"{id} {msg}"
  unless ids.length == 40 do throw s!"expected 40 hardware cases, got {ids.length}"

#eval show IO Unit from do
  if let .error msg := checkAll (include_str "../hardware/cases.tsv") then
    throw (IO.userError msg)

end A64Test.Hardware

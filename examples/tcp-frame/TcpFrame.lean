/-!
Length-prefixed frame model: a minimal Lean review example.

This is a *model* of a framing decoder, not production C/Rust code.
It shows the shape of a good small target: a pure function, a clear
specification, and theorems that would fail if the boundary conditions
(`<` vs `<=`, oversize handling, incomplete input) were wrong.
-/

namespace TcpFrame

/-- Maximum accepted payload length, in elements. -/
def maxPayload : Nat := 1024

inductive DecodeResult where
  | needMore
  | reject
  | ok (payload rest : List Nat)
deriving DecidableEq, Repr

/-- Encode: one length element followed by the payload. -/
def encode (payload : List Nat) : List Nat :=
  payload.length :: payload

/-- Decode one frame from the head of the buffer.
    Oversize is rejected before waiting for more bytes, so a hostile
    length prefix cannot make the receiver buffer unboundedly. -/
def decode : List Nat → DecodeResult
  | [] => .needMore
  | n :: rest =>
      if n > maxPayload then .reject
      else if rest.length < n then .needMore
      else .ok (rest.take n) (rest.drop n)

/-- Round-trip: any in-limit payload survives encode then decode. -/
theorem decode_encode (payload : List Nat)
    (h : payload.length ≤ maxPayload) :
    decode (encode payload) = .ok payload [] := by
  simp [encode, decode, Nat.not_lt.mpr h]

/-- An oversize length prefix is always rejected, whatever follows. -/
theorem decode_rejects_oversize (n : Nat) (rest : List Nat)
    (h : n > maxPayload) :
    decode (n :: rest) = .reject := by
  simp [decode, h]

/-- An incomplete in-limit frame asks for more bytes; it never
    consumes a partial payload as if it were complete. -/
theorem decode_incomplete (n : Nat) (rest : List Nat)
    (hlimit : n ≤ maxPayload) (hshort : rest.length < n) :
    decode (n :: rest) = .needMore := by
  simp [decode, Nat.not_lt.mpr hlimit, hshort]

/-- Empty input is incomplete, not an error and not an empty frame. -/
theorem decode_empty : decode [] = .needMore := rfl

/-- Encoding adds exactly one length element. -/
theorem encode_length (payload : List Nat) :
    (encode payload).length = payload.length + 1 := rfl

end TcpFrame

-- Axiom audit: each line must report no axioms, or only the standard
-- `propext`, `Classical.choice`, `Quot.sound`. Anything else
-- (especially `sorryAx`) means the proof is not complete.
#print axioms TcpFrame.decode_encode
#print axioms TcpFrame.decode_rejects_oversize
#print axioms TcpFrame.decode_incomplete

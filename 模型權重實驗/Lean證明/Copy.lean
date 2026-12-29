/-!
# 限制只能照抄時，輸出一定不會改字

不需要任何外掛的數學庫。`model` 代表語言模型，內容完全不設限，可以很準，也可以亂猜。
要證明的是：不論模型怎麼選，拿掉另外插入的片段（`mark`）以後，輸出和原文一個位元組都不差。
`mark` 在這裡可以是任何位元組。插入的是不是只有標點，要由產生標點的程式另外檢查，這裡沒有證明。
-/

namespace Copy

/-- 模型每一步輸出的一段位元組。一個字可能切成好幾段，例如「痰」是 E7 97 和 B0。 -/
abbrev Piece := List UInt8

/-- 准許的一步：另外插入一段（設計上只插標點），或照原文往下抄一段。 -/
inductive Step
  | mark (text : Piece)
  | copy (text : Piece)

/-- `Legal rest steps`：從還沒抄的 `rest` 開始，走完 `steps` 剛好抄完。
抄的那一段必須是剩下原文的開頭，模型不能自己造字。 -/
inductive Legal : Piece → List Step → Prop
  | done : Legal [] []
  | mark {rest steps} (text) : Legal rest steps → Legal rest (Step.mark text :: steps)
  | copy {rest steps} (text) : Legal rest steps → Legal (text ++ rest) (Step.copy text :: steps)

/-- 拿掉插入片段後的輸出。 -/
def bare : List Step → Piece
  | [] => []
  | Step.mark _ :: more => bare more
  | Step.copy text :: more => text ++ bare more

/-- 只要每一步都合規，去掉標點後的輸出就是原文。 -/
theorem bare_eq {source : Piece} {steps : List Step} (h : Legal source steps) :
    bare steps = source := by
  induction h with
  | done => rfl
  | mark _ _ ih => simpa [bare] using ih
  | copy _ _ ih => simp [bare, ih]

/-- 把關。模型想輸出的段落若不是剩下原文的開頭，或是空的，就改抄下一個位元組。 -/
def guard (rest wish : Piece) : Piece :=
  if wish ≠ [] ∧ wish <+: rest then wish else rest.take 1

theorem guard_prefix (rest wish : Piece) : guard rest wish <+: rest := by
  unfold guard
  split
  · rename_i h; exact h.2
  · exact List.take_prefix 1 rest

theorem guard_ne_nil {rest wish : Piece} (h : rest ≠ []) : guard rest wish ≠ [] := by
  unfold guard
  split
  · rename_i h'; exact h'.1
  · cases rest with
    | nil => exact absurd rfl h
    | cons a t => simp

/-- 解碼迴圈。`model` 看到已抄的和剩下的，回答要不要先加標點，以及想輸出哪一段。
這裡對 `model` 沒有任何假設。`fuel` 只是告訴 Lean 迴圈會停，見 `enough`。 -/
def decode (model : Piece → Piece → Option Piece × Piece) : Nat → Piece → Piece → List Step
  | _, _, [] => []
  | 0, _, _ :: _ => []
  | fuel + 1, before, a :: t =>
    let part := guard (a :: t) (model before (a :: t)).2
    let more := decode model fuel (before ++ part) ((a :: t).drop part.length)
    match (model before (a :: t)).1 with
    | some m => Step.mark m :: Step.copy part :: more
    | none => Step.copy part :: more

/-- 步數上限給到原文長度就夠用：每一步至少抄掉一個位元組，迴圈一定抄完，而且每一步都合規。 -/
theorem enough (model : Piece → Piece → Option Piece × Piece) :
    ∀ (fuel : Nat) (before rest : Piece), rest.length ≤ fuel → Legal rest (decode model fuel before rest) := by
  intro fuel
  induction fuel with
  | zero =>
    intro before rest h
    cases rest with
    | nil => exact Legal.done
    | cons a t => simp at h
  | succ n ih =>
    intro before rest h
    cases rest with
    | nil => exact Legal.done
    | cons a t =>
      have hp := guard_prefix (a :: t) (model before (a :: t)).2
      have hn : 0 < (guard (a :: t) (model before (a :: t)).2).length :=
        List.length_pos_iff.mpr (guard_ne_nil (by simp))
      have join := List.prefix_iff_eq_append.mp hp
      have later := ih (before ++ guard (a :: t) (model before (a :: t)).2)
        ((a :: t).drop (guard (a :: t) (model before (a :: t)).2).length)
        (by simp only [List.length_drop, List.length_cons] at *; omega)
      have step := Legal.copy (guard (a :: t) (model before (a :: t)).2) later
      rw [join] at step
      unfold decode
      simp only
      split
      · exact Legal.mark _ step
      · exact step

/-- **主結論。** 任何模型、任何原文：去掉插入片段後的輸出等於原文。 -/
theorem never_changes_a_word (model : Piece → Piece → Option Piece × Piece) (source : Piece) :
    bare (decode model source.length [] source) = source :=
  bare_eq (enough model source.length [] source (Nat.le_refl _))

end Copy

-- 列出這個結論用到的公設。只該出現 Lean 的標準公設，出現 sorryAx 就表示有地方沒有證完。
#print axioms Copy.never_changes_a_word

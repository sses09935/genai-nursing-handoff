/-!
# 有限項加總的小工具

權重和活化值都是電腦裡的浮點數，每一個都剛好是有理數，所以用有理數 `Rat` 就涵蓋全部可能的權重。
這裡只準備後面要用的幾條加總性質。
-/

/-- `∑ i, f i`，i 從 0 到 n−1。 -/
def total : (n : Nat) → (Fin n → Rat) → Rat
  | 0, _ => 0
  | n + 1, f => f 0 + total n (fun i => f i.succ)

theorem total_congr {n : Nat} {f g : Fin n → Rat} (h : ∀ i, f i = g i) : total n f = total n g := by
  rw [show f = g from funext h]

theorem total_zero (n : Nat) : total n (fun _ => 0) = 0 := by
  induction n with
  | zero => rfl
  | succ n ih => simp only [total, ih]; grind

theorem total_add {n : Nat} (f g : Fin n → Rat) :
    total n (fun i => f i + g i) = total n f + total n g := by
  induction n with
  | zero => simp only [total]; grind
  | succ n ih => simp only [total, ih]; grind

theorem total_mul {n : Nat} (c : Rat) (f : Fin n → Rat) :
    total n (fun i => c * f i) = c * total n f := by
  induction n with
  | zero => simp only [total]; grind
  | succ n ih => simp only [total, ih]; grind

theorem total_mul_right {n : Nat} (c : Rat) (f : Fin n → Rat) :
    total n (fun i => f i * c) = total n f * c := by
  induction n with
  | zero => simp only [total]; grind
  | succ n ih => simp only [total, ih]; grind

/-- 兩層加總可以交換順序。 -/
theorem total_comm {m n : Nat} (f : Fin m → Fin n → Rat) :
    total m (fun i => total n (fun j => f i j)) = total n (fun j => total m (fun i => f i j)) := by
  induction m with
  | zero => simp only [total, total_zero]
  | succ m ih => simp only [total, ih, total_add]

theorem total_nonneg {n : Nat} {f : Fin n → Rat} (h : ∀ i, 0 ≤ f i) : 0 ≤ total n f := by
  induction n with
  | zero => simp only [total]; grind
  | succ n ih =>
    have a := h 0
    have b := ih (fun i => h i.succ)
    simp only [total]; grind

/-- 每一項都不比較大，加起來也不會比較大。 -/
theorem total_le {n : Nat} {f g : Fin n → Rat} (h : ∀ i, f i ≤ g i) : total n f ≤ total n g := by
  induction n with
  | zero => simp only [total]; grind
  | succ n ih =>
    have a := h 0
    have b := ih (fun i => h i.succ)
    simp only [total]; grind

/-- 每一項都不是負的、加起來又是零，那每一項都是零。 -/
theorem each_zero {n : Nat} {f : Fin n → Rat} (h : ∀ i, 0 ≤ f i) (z : total n f = 0) :
    ∀ i, f i = 0 := by
  induction n with
  | zero => intro i; exact i.elim0
  | succ n ih =>
    have a := h 0
    have b := total_nonneg (fun i => h i.succ)
    simp only [total] at z
    have z0 : f 0 = 0 := by grind
    have zs : total n (fun i => f i.succ) = 0 := by grind
    intro i
    refine Fin.cases z0 (fun j => ?_) i
    exact ih (fun i => h i.succ) zs j

theorem square_nonneg (x : Rat) : 0 ≤ x * x := by
  rcases Rat.le_total (a := 0) (b := x) with h | h
  · exact Rat.mul_nonneg h h
  · have : 0 ≤ (-x) * (-x) := Rat.mul_nonneg (by grind) (by grind)
    grind

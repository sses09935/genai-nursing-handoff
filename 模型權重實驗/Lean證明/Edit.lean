import Sum

/-!
# 改最後一層權重，選字會怎麼變

模型每一步先算出一個向量 `x`，再和每個詞元 `s` 的向量 `u s` 相乘得到分數，分數最高的就是輸出的詞元。
權重改寫只在 `x` 上加一段 `D a`：`a` 是這一步的活化值，`D` 是加進權重的改動。
最後的正規化是把所有分數乘上同一個正數 `c`。

這裡證明三件事。
1. 正規化不影響選字，所以改動對選字的影響是精確的加法，沒有近似。
2. 要改對一個字，或保證原本對的字不變，各需要什麼條件。
3. 「改動越小越好，又要最接近想要的推力」這個問題，解滿足一組方程式時就是唯一的最佳解。
-/

namespace Edit

/-- 內積。 -/
def dot {n : Nat} (u v : Fin n → Rat) : Rat := total n (fun i => u i * v i)

/-- 矩陣乘上向量。 -/
def act {m n : Nat} (D : Fin m → Fin n → Rat) (a : Fin n → Rat) : Fin m → Rat :=
  fun i => dot (D i) a

theorem dot_add {n : Nat} (u v w : Fin n → Rat) :
    dot u (fun i => v i + w i) = dot u v + dot u w := by
  unfold dot
  rw [← total_add]
  exact total_congr (fun i => by grind)

theorem add_dot {n : Nat} (u v w : Fin n → Rat) :
    dot (fun i => u i + v i) w = dot u w + dot v w := by
  unfold dot
  rw [← total_add]
  exact total_congr (fun i => by grind)

/-! ## 一、選字 -/

/-- 詞元 `t` 的分數嚴格高於其他所有詞元，也就是模型會選它。 -/
def Chosen {T : Type} (score : T → Rat) (t : T) : Prop := ∀ s, s ≠ t → score s < score t

/-- 全部分數乘上同一個正數，選到的詞元不變。 -/
theorem scale_keeps_choice {T : Type} {c : Rat} (hc : 0 < c) (score : T → Rat) (t : T) :
    Chosen (fun s => c * score s) t ↔ Chosen score t := by
  constructor
  · intro h s hs
    exact (Rat.mul_lt_mul_left hc).mp (h s hs)
  · intro h s hs
    exact (Rat.mul_lt_mul_left hc).mpr (h s hs)

/-- **改動的影響是精確的加法。** 不管改動後的正規化倍率 `c` 是多少，
選到 `t` 的條件就是「原本的分數加上推力」最高。 -/
theorem choice_after_edit {T : Type} {m n : Nat} {c : Rat} (hc : 0 < c)
    (u : T → Fin m → Rat) (x : Fin m → Rat) (D : Fin m → Fin n → Rat) (a : Fin n → Rat) (t : T) :
    Chosen (fun s => c * dot (u s) (fun i => x i + act D a i)) t ↔
      Chosen (fun s => dot (u s) x + dot (u s) (act D a)) t := by
  rw [scale_keeps_choice hc]
  simp only [dot_add]

/-- **改對一個字的條件。** 對每個競爭者 `s`，推力的差要大過原本落後的差。 -/
theorem repairs {T : Type} {m n : Nat} {c : Rat} (hc : 0 < c)
    (u : T → Fin m → Rat) (x : Fin m → Rat) (D : Fin m → Fin n → Rat) (a : Fin n → Rat) (t : T)
    (h : ∀ s, s ≠ t →
      dot (u s) x - dot (u t) x < dot (u t) (act D a) - dot (u s) (act D a)) :
    Chosen (fun s => c * dot (u s) (fun i => x i + act D a i)) t := by
  rw [choice_after_edit hc]
  intro s hs
  have := h s hs
  grind

/-- **不傷到原本對的字。** 原本領先的差，大過推力可能造成的落差，選字就不變。 -/
theorem keeps {T : Type} {m n : Nat} {c : Rat} (hc : 0 < c)
    (u : T → Fin m → Rat) (x : Fin m → Rat) (D : Fin m → Fin n → Rat) (a : Fin n → Rat) (t : T)
    (h : ∀ s, s ≠ t →
      dot (u s) (act D a) - dot (u t) (act D a) < dot (u t) x - dot (u s) x) :
    Chosen (fun s => c * dot (u s) (fun i => x i + act D a i)) t := by
  rw [choice_after_edit hc]
  intro s hs
  have := h s hs
  grind

/-! ## 二、改動怎麼算出來 -/

variable {k n : Nat}

/-- 一列權重 `d` 的代價。`A j` 是第 j 筆活化值，`r j` 是希望的推力，`w j` 是這筆的份量，
要保護的位置就把 `r j` 設成 0。最後一項讓改動越小越好。 -/
def cost (A : Fin k → Fin n → Rat) (r w : Fin k → Rat) (lam : Rat) (d : Fin n → Rat) : Rat :=
  total k (fun j => w j * ((dot d (A j) - r j) * (dot d (A j) - r j))) +
    lam * total n (fun l => d l * d l)

/-- 程式解的方程式：`(∑ j, w j • A j (A j)ᵀ + lam • I) d = ∑ j, w j • r j • A j`，移項後每一格都是 0。 -/
def Solves (A : Fin k → Fin n → Rat) (r w : Fin k → Rat) (lam : Rat) (d : Fin n → Rat) : Prop :=
  ∀ l, total k (fun j => w j * (dot d (A j) - r j) * A j l) + lam * d l = 0

/-- 偏離 `h` 時多出來的代價。 -/
def extra (A : Fin k → Fin n → Rat) (w : Fin k → Rat) (lam : Rat) (h : Fin n → Rat) : Rat :=
  total k (fun j => w j * (dot h (A j) * dot h (A j))) + lam * total n (fun l => h l * h l)

/-- 解滿足方程式時，任何偏離都剛好多出 `extra`，交叉項全部消掉。 -/
theorem cost_shift (A : Fin k → Fin n → Rat) (r w : Fin k → Rat) (lam : Rat) (d h : Fin n → Rat)
    (hd : Solves A r w lam d) :
    cost A r w lam (fun l => d l + h l) = cost A r w lam d + extra A w lam h := by
  -- 交叉項：先換成對 l 加總，再用方程式變成 0
  have cross : total k (fun j => w j * (dot d (A j) - r j) * dot h (A j)) +
      lam * total n (fun l => d l * h l) = 0 := by
    have e1 : total k (fun j => w j * (dot d (A j) - r j) * dot h (A j)) =
        total n (fun l => h l * total k (fun j => w j * (dot d (A j) - r j) * A j l)) := by
      have : ∀ j, w j * (dot d (A j) - r j) * dot h (A j) =
          total n (fun l => h l * (w j * (dot d (A j) - r j) * A j l)) := by
        intro j
        unfold dot
        rw [← total_mul]
        exact total_congr (fun l => by grind)
      rw [total_congr this, total_comm]
      exact total_congr (fun l => total_mul _ _)
    rw [e1, ← total_mul, ← total_add]
    have : ∀ l, h l * total k (fun j => w j * (dot d (A j) - r j) * A j l) + lam * (d l * h l) = 0 := by
      intro l
      have := hd l
      grind
    rw [total_congr this, total_zero]
  unfold cost extra
  have s1 : total k (fun j => w j * ((dot (fun l => d l + h l) (A j) - r j) *
        (dot (fun l => d l + h l) (A j) - r j))) =
      total k (fun j => w j * ((dot d (A j) - r j) * (dot d (A j) - r j))) +
        (total k (fun j => w j * (dot h (A j) * dot h (A j))) +
          2 * total k (fun j => w j * (dot d (A j) - r j) * dot h (A j))) := by
    rw [← total_mul, ← total_add, ← total_add]
    exact total_congr (fun j => by rw [add_dot]; grind)
  have s2 : total n (fun l => (d l + h l) * (d l + h l)) =
      total n (fun l => d l * d l) + (total n (fun l => h l * h l) + 2 * total n (fun l => d l * h l)) := by
    rw [← total_mul, ← total_add, ← total_add]
    exact total_congr (fun l => by grind)
  rw [s1, s2]
  grind

theorem extra_nonneg (A : Fin k → Fin n → Rat) (w : Fin k → Rat) (lam : Rat) (h : Fin n → Rat)
    (hw : ∀ j, 0 ≤ w j) (hl : 0 < lam) : 0 ≤ extra A w lam h := by
  have a := total_nonneg (fun j => Rat.mul_nonneg (hw j) (square_nonneg (dot h (A j))))
  have b := total_nonneg (fun l => square_nonneg (h l))
  have c := Rat.mul_nonneg (Rat.le_of_lt hl) b
  unfold extra
  grind

/-- **最佳解。** 滿足方程式的 `d`，代價不會高於其他任何一個改動 `e`。 -/
theorem solves_is_best (A : Fin k → Fin n → Rat) (r w : Fin k → Rat) (lam : Rat) (d e : Fin n → Rat)
    (hw : ∀ j, 0 ≤ w j) (hl : 0 < lam) (hd : Solves A r w lam d) :
    cost A r w lam d ≤ cost A r w lam e := by
  have shift := cost_shift A r w lam d (fun l => e l - d l) hd
  have same : (fun l => d l + (e l - d l)) = e := funext (fun l => by grind)
  rw [same] at shift
  have := extra_nonneg A w lam (fun l => e l - d l) hw hl
  grind

/-- **唯一。** 代價一樣低的改動，就是同一個改動。 -/
theorem best_is_unique (A : Fin k → Fin n → Rat) (r w : Fin k → Rat) (lam : Rat) (d e : Fin n → Rat)
    (hw : ∀ j, 0 ≤ w j) (hl : 0 < lam) (hd : Solves A r w lam d)
    (h : cost A r w lam e ≤ cost A r w lam d) : e = d := by
  have shift := cost_shift A r w lam d (fun l => e l - d l) hd
  have same : (fun l => d l + (e l - d l)) = e := funext (fun l => by grind)
  rw [same] at shift
  have a := total_nonneg (fun j => Rat.mul_nonneg (hw j) (square_nonneg (dot (fun l => e l - d l) (A j))))
  have b := total_nonneg (fun l => square_nonneg (e l - d l))
  have small : lam * total n (fun l => (e l - d l) * (e l - d l)) ≤ 0 := by
    unfold extra at shift
    grind
  have zero : total n (fun l => (e l - d l) * (e l - d l)) = 0 := by
    rcases Classical.em (0 < total n (fun l => (e l - d l) * (e l - d l))) with pos | no
    · have := Rat.mul_pos hl pos
      grind
    · grind
  funext l
  have sq := each_zero (fun l => square_nonneg (e l - d l)) zero l
  rcases Rat.mul_eq_zero.mp sq with h | h <;> grind

/-! ## 三、整個矩陣

上面都是一列一列地證。第一式的 `D` 是整個矩陣，這裡證明它的代價就是每一列代價的總和，
所以每一列都是最佳解時，整個矩陣也是最佳解，而且只有這一個。 -/

/-- 第一式：整個矩陣 `D` 的代價，`∑ j, w j ‖D (A j) − R j‖² + lam ‖D‖²`。`R j` 是第 j 筆希望的推力，是一個向量。 -/
def matrixCost {m : Nat} (A : Fin k → Fin n → Rat) (R : Fin k → Fin m → Rat) (w : Fin k → Rat)
    (lam : Rat) (D : Fin m → Fin n → Rat) : Rat :=
  total k (fun j => w j * total m (fun i => (act D (A j) i - R j i) * (act D (A j) i - R j i))) +
    lam * total m (fun i => total n (fun l => D i l * D i l))

/-- 整個矩陣的代價，等於每一列代價的總和。 -/
theorem matrix_cost_rows {m : Nat} (A : Fin k → Fin n → Rat) (R : Fin k → Fin m → Rat)
    (w : Fin k → Rat) (lam : Rat) (D : Fin m → Fin n → Rat) :
    matrixCost A R w lam D = total m (fun i => cost A (fun j => R j i) w lam (D i)) := by
  have a : total m (fun i => total k (fun j =>
        w j * ((dot (D i) (A j) - R j i) * (dot (D i) (A j) - R j i)))) =
      total k (fun j => w j * total m (fun i =>
        (dot (D i) (A j) - R j i) * (dot (D i) (A j) - R j i))) := by
    rw [total_comm]
    exact total_congr (fun j => total_mul _ _)
  have b : total m (fun i => lam * total n (fun l => D i l * D i l)) =
      lam * total m (fun i => total n (fun l => D i l * D i l)) := total_mul _ _
  unfold matrixCost cost act
  rw [total_add, a, b]

/-- **整個矩陣的最佳解。** 每一列都滿足第二式時，第一式的代價不會高於其他任何矩陣。 -/
theorem matrix_solves_is_best {m : Nat} (A : Fin k → Fin n → Rat) (R : Fin k → Fin m → Rat)
    (w : Fin k → Rat) (lam : Rat) (D E : Fin m → Fin n → Rat) (hw : ∀ j, 0 ≤ w j) (hl : 0 < lam)
    (hd : ∀ i, Solves A (fun j => R j i) w lam (D i)) :
    matrixCost A R w lam D ≤ matrixCost A R w lam E := by
  rw [matrix_cost_rows, matrix_cost_rows]
  exact total_le (fun i => solves_is_best A (fun j => R j i) w lam (D i) (E i) hw hl (hd i))

/-- **唯一。** 代價一樣低的矩陣，就是同一個矩陣。 -/
theorem matrix_best_is_unique {m : Nat} (A : Fin k → Fin n → Rat) (R : Fin k → Fin m → Rat)
    (w : Fin k → Rat) (lam : Rat) (D E : Fin m → Fin n → Rat) (hw : ∀ j, 0 ≤ w j) (hl : 0 < lam)
    (hd : ∀ i, Solves A (fun j => R j i) w lam (D i))
    (h : matrixCost A R w lam E ≤ matrixCost A R w lam D) : E = D := by
  rw [matrix_cost_rows, matrix_cost_rows] at h
  have row : ∀ i, cost A (fun j => R j i) w lam (D i) ≤ cost A (fun j => R j i) w lam (E i) :=
    fun i => solves_is_best A (fun j => R j i) w lam (D i) (E i) hw hl (hd i)
  have gap := each_zero (f := fun i =>
      cost A (fun j => R j i) w lam (E i) - cost A (fun j => R j i) w lam (D i))
    (fun i => by have := row i; grind) (by
      have up := total_nonneg (f := fun i =>
        cost A (fun j => R j i) w lam (E i) - cost A (fun j => R j i) w lam (D i))
        (fun i => by have := row i; grind)
      have split := total_add (fun i =>
        cost A (fun j => R j i) w lam (E i) - cost A (fun j => R j i) w lam (D i))
        (fun i => cost A (fun j => R j i) w lam (D i))
      rw [total_congr (g := fun i => cost A (fun j => R j i) w lam (E i)) (fun i => by grind)] at split
      grind)
  funext i
  exact best_is_unique A (fun j => R j i) w lam (D i) (E i) hw hl (hd i) (by have := gap i; grind)

end Edit

-- 只該出現 Lean 的標準公設。出現 sorryAx 就表示有地方沒有證完。
#print axioms Edit.choice_after_edit
#print axioms Edit.repairs
#print axioms Edit.keeps
#print axioms Edit.solves_is_best
#print axioms Edit.best_is_unique
#print axioms Edit.matrix_cost_rows
#print axioms Edit.matrix_solves_is_best
#print axioms Edit.matrix_best_is_unique

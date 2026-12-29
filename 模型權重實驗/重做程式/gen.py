# 把實測逐句寫進 Counts.lean，計數由 Lean 核心算。用法：gen.py 輸出檔 名稱=改前.jsonl,改後.jsonl …
# 名稱前面加 + 的另外計數，不列入保留句合計。
import json,sys
strip=lambda s:''.join(c for c in s if not c.isspace() and c not in '，。；、')
esc=lambda s:'"'+s.replace('\\','\\\\').replace('"','\\"').replace('\n','\\n')+'"'
rd=lambda p:{r['src']:r for r in map(json.loads,open(p,encoding='utf-8'))}
from math import comb
out=['''/-!
# 改權重前後，抄錯字的句數

每一列是一句保留句：原文、改之前的模型輸出、改之後的模型輸出。輸出是從實際推論程式原樣存下來的。
下面每個數字都由 Lean 的核心從這些文字算出來，不是另外填的。改掉任何一個字，編譯就會失敗。

「改字」的意思是：拿掉空白和標點（，。；、）以後，輸出和原文不完全相同。
-/

namespace Counts

structure Row where
  source : String
  before : String
  after : String

def marks : List Char := ['，', '。', '；', '、']

/-- 拿掉空白和標點。 -/
def bare (s : String) : List Char :=
  s.toList.filter (fun c => !(c.isWhitespace || marks.contains c))

def wrongBefore (r : Row) : Bool := bare r.before != bare r.source
def wrongAfter (r : Row) : Bool := bare r.after != bare r.source

/-- 原本改字、現在沒改字。 -/
def fixed (r : Row) : Bool := wrongBefore r && !wrongAfter r
/-- 原本沒改字、現在改字。 -/
def broken (r : Row) : Bool := !wrongBefore r && wrongAfter r

/-- n 個裡面取 k 個的組合數。 -/
def choose : Nat → Nat → Nat
  | _, 0 => 1
  | 0, _ + 1 => 0
  | n + 1, k + 1 => choose n k + choose n (k + 1)

/-- 配對符號檢定：如果改與不改沒有差別，n 句有變化的句子裡，最多 k 句往較少的那一邊的情形有幾種。 -/
def tail (n k : Nat) : Nat := ((List.range (k + 1)).map (choose n)).sum
''']
total=[]; tb=ta=tf=tk=0
for a in sys.argv[2:]:
    own=a.startswith('+'); name,files=a.lstrip('+').split('='); b,f=map(rd,files.split(',')); rows=[(s,b[s]['out'],f[s]['out']) for s in b if s in f]; assert len(rows)==len(b)==len(f),(name,len(rows),len(b),len(f))
    wb=sum(strip(x)!=strip(s) for s,x,_ in rows); wa=sum(strip(y)!=strip(s) for s,_,y in rows); fx=sum(strip(x)!=strip(s)==strip(y) for s,x,y in rows); bk=sum(strip(x)==strip(s)!=strip(y) for s,x,y in rows)
    if not own: tb+=wb; ta+=wa; tf+=fx; tk+=bk; total.append(name)
    if own: out.append('/-- 系統實際會送進模型的句子，不是保留句，另外計數。 -/')
    out.append(f'def {name} : List Row := [\n'+',\n'.join('  ⟨'+', '.join(map(esc,r))+'⟩' for r in rows)+'\n]\n')
    out.append(f'theorem {name}_size : {name}.length = {len(rows)} := by decide +kernel\ntheorem {name}_before : ({name}.filter wrongBefore).length = {wb} := by decide +kernel\ntheorem {name}_after : ({name}.filter wrongAfter).length = {wa} := by decide +kernel\ntheorem {name}_fixed : ({name}.filter fixed).length = {fx} := by decide +kernel\ntheorem {name}_broken : ({name}.filter broken).length = {bk} := by decide +kernel\n')
    print(name,len(rows),'改前',wb,'改後',wa,'修好',fx,'弄壞',bk)
al=' ++ '.join(total); n,k=tf+tk,min(tf,tk); p=2*sum(comb(n,i) for i in range(k+1))/2**n if n else 1
out.append(f'/-- 全部保留句合在一起。 -/\ndef all : List Row := {al}\n\ntheorem all_before : (all.filter wrongBefore).length = {tb} := by decide +kernel\ntheorem all_after : (all.filter wrongAfter).length = {ta} := by decide +kernel\ntheorem all_fixed : (all.filter fixed).length = {tf} := by decide +kernel\ntheorem all_broken : (all.filter broken).length = {tk} := by decide +kernel\n')
sig=2*sum(comb(n,i) for i in range(k+1))*100<5*2**n if n else False
out.append(f'/-- 雙尾符號檢定的 p 值是 `2 * tail {n} {k} / 2 ^ {n}`，約 {p:.4f}。{"小於" if sig else "沒有小於"} 0.05。 -/\ntheorem sign_test : {"" if sig else "¬ "}(2 * tail {n} {k} * 100 < 5 * 2 ^ {n}) := by decide +kernel\n')
out.append('end Counts\n\n#print axioms Counts.all_before\n#print axioms Counts.all_after\n#print axioms Counts.sign_test\n')
open(sys.argv[1],'w',encoding='utf-8').write('\n'.join(out)); print('合計 改前',tb,'改後',ta,'修',tf,'壞',tk,'p',round(p,4))

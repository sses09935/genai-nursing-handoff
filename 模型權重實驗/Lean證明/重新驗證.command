#!/bin/zsh -f
# 由 Lean 4 從頭檢查這個資料夾裡的全部證明。不連網，不改任何檔案。
cd -- "${0:A:h}" || exit 1
LEAN="${LEAN:-$HOME/.local/share/lean4/bin/lean}"
if [[ ! -x "$LEAN" ]]; then
  print "找不到 Lean 4。請從 https://github.com/leanprover/lean4/releases 下載 4.37.1 版，解壓到 ~/.local/share/lean4，或用 LEAN=路徑 指定。"
  exit 1
fi
"$LEAN" --version
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
bad=0; log=""
for f in Sum Copy Edit Counts; do
  out=$(LEAN_PATH="$T" "$LEAN" -o "$T/$f.olean" "$f.lean" 2>&1) || bad=1
  print "\n== $f.lean"; print -r -- "${out:-沒有錯誤}"; log+="$out"
done
if grep -q sorry <<< "$log$(cat Sum.lean Copy.lean Edit.lean Counts.lean | grep -v '^--\|sorryAx')"; then bad=1; print "\n有地方沒有證完（sorry）。"; fi
if (( bad )); then print "\n結果：沒有通過。"; exit 1; fi
print "\n結果：四個檔案全部通過，沒有未證完的地方。"

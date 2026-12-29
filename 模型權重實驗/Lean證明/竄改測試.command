#!/bin/zsh -f
# 故意改錯，看 Lean 4 會不會抓到。只改暫存複本，這個資料夾的檔案不會動。
cd -- "${0:A:h}" || exit 1
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
try() {
  rm -rf "$T/x"; mkdir "$T/x"; cp ./*.lean "$T/x/"; cp ./重新驗證.command "$T/x/"
  print "\n────────\n竄改：$1"; sed -i '' "$2" "$T/x/$3"
  if cmp -s "$3" "$T/x/$3"; then print "竄改沒有成功，這項不算。"; return; fi
  if "$T/x/重新驗證.command" > "$T/out" 2>&1; then print "沒有抓到，仍然顯示通過。"; else print "抓到了。Lean 說："; grep -m1 -A3 'error' "$T/out" | cut -c1-160; tail -1 "$T/out"; fi
}
try '把「改之後抄錯 8 句」寫成 7 句' 's/all.filter wrongAfter).length = 8/all.filter wrongAfter).length = 7/' Counts.lean
try '把一句實際輸出裡的「家屿」偷偷改成「家屬」' '1,/家屿/s/家屿/家屬/' Counts.lean
try '把一個證明換成「先跳過」（sorry）' 's/^theorem scale_keeps_choice.*/&/; s/^  rw \[scale_keeps_choice hc\]$/  sorry/' Edit.lean
print

import re
W='入院時|本班|主訴|家屬詢問|夜間|請下一班|上午|檢查顯示|病人表示|處乾燥|與前一天相同|後有改善|尚未緩解|精神尚可|待確認'
def kind(s,i,n):
    if i>=n: return '字列'
    return '病況' if re.search(W,s) and len(s)<34 and not re.search(r'[「」：A-Za-z0-9]',s) else '文件'

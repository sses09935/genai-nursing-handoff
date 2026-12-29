# 對照：同一個張量換成 F16 存法、改動是零。確認改善不是換存法造成的。
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import phi,patch
name='blk.31.ffn_down.weight'; print(patch.write(sys.argv[1],{name:phi.tensor(name)}))

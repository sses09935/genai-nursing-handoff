# Phi-4-mini 的位元組層級 BPE，只用標準函式庫。以既有紀錄的輸入詞元數核對。
import json,os,re,unicodedata,functools
T=os.path.expanduser('~/Library/Application Support/GenAI-Handoff/models/phi4-mini/tokenizer.json')
d=json.load(open(T,encoding='utf-8')); V=d['model']['vocab']; INV={v:k for k,v in V.items()}
R={}
for i,m in enumerate(d['model']['merges']): R[tuple(m) if isinstance(m,list) else tuple(m.split(' '))]=i
SP={a['content']:a['id'] for a in d['added_tokens']}
def b2u():
    bs=list(range(33,127))+list(range(161,173))+list(range(174,256)); cs=bs[:]; n=0
    for b in range(256):
        if b not in bs: bs.append(b); cs.append(256+n); n+=1
    return dict(zip(bs,map(chr,cs)))
B=b2u(); U={v:k for k,v in B.items()}
@functools.lru_cache(None)
def bpe(tok):
    w=list(tok)
    while len(w)>1:
        r,i=min((R.get((w[i],w[i+1]),1<<30),i) for i in range(len(w)-1))
        if r==1<<30: break
        a,b=w[i],w[i+1]; out=[]; j=0
        while j<len(w):
            if j<len(w)-1 and w[j]==a and w[j+1]==b: out.append(a+b); j+=2
            else: out.append(w[j]); j+=1
        w=out
    return tuple(V[x] for x in w)
L=lambda c:unicodedata.category(c)[0]=='L'; N=lambda c:unicodedata.category(c)[0]=='N'
def split(s):
    # gpt-4o 系列的預切規則：[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+
    i=0; out=[]
    while i<len(s):
        c=s[i]; j=i
        if (not L(c) and not N(c) and c not in '\r\n' and i+1<len(s) and L(s[i+1])) or L(c):
            j=i+(0 if L(c) else 1)
            while j<len(s) and L(s[j]): j+=1
        elif N(c):
            while j<len(s) and N(s[j]) and j-i<3: j+=1
        else:
            k=i+(1 if c==' ' and i+1<len(s) and not s[i+1].isspace() and not L(s[i+1]) and not N(s[i+1]) else 0)
            if not s[k].isspace():
                j=k
                while j<len(s) and not s[j].isspace() and not L(s[j]) and not N(s[j]): j+=1
                while j<len(s) and s[j] in '\r\n': j+=1
            else:
                while j<len(s) and s[j].isspace(): j+=1
                if j<len(s) and j-i>1: j-=1
        out.append(s[i:j]); i=j
    return out
def enc(s):
    ids=[]
    for part in re.split('('+'|'.join(map(re.escape,sorted(SP,key=len,reverse=True)))+')',s):
        if part in SP: ids.append(SP[part])
        elif part:
            for w in split(part): ids+=bpe(''.join(B[b] for b in w.encode()))
    return ids
def raw(i): return b''.join(bytes([U[c]]) for c in INV[i]) if i in INV else b'<%d>'%i
def dec(ids): return b''.join(raw(i) for i in ids if i in INV and i not in SP.values()).decode(errors='replace')
if __name__=='__main__':
    import sys
    print('預切規則',[p for p in json.dumps(d['pre_tokenizer'],ensure_ascii=False)[:400:1]] and json.dumps(d['pre_tokenizer'],ensure_ascii=False)[:420])
    for w in '痰痠瘀痂癢疹膿囈躁骶踝顳髕痔臀脹':
        ids=enc('有'+w); print(w,w.encode().hex(),[(i,raw(i).hex(),raw(i).decode(errors='replace')) for i in enc(w)],'｜前接「有」',[raw(i).decode(errors='replace') if raw(i).decode(errors='replace').isprintable() and '�' not in raw(i).decode(errors='replace') else raw(i).hex() for i in ids])

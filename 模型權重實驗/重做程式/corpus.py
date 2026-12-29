# 調整用語料：系統自己的說明文件加上臨床詞組合句。排除保留句與開發句，固定亂數。
import re,json,random,glob,os,sys
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import tok
D=os.path.dirname(os.path.abspath(__file__))+'/'; S=D+'../site/'
held=[s for v in json.load(open(D+'heldout.json',encoding='utf-8')).values() for s in v]; dv=json.load(open(D+'dev.json',encoding='utf-8')); dev=[s for v in (dv.values() if isinstance(dv,dict) else [dv]) for s in v]
core=lambda s:re.sub(r'[^\u4e00-\u9fff]','',s); ban=set()
for s in held+dev:
    c=core(s); ban|={c[i:i+6] for i in range(max(1,len(c)-5))}
docs=[]
for f in ['使用說明.txt','紅隊測試.md','GenAI護理交接班系統_KPI定義與實務依據.md','臺灣交班範例依據.md']+glob.glob(S+'src/render/*.rs')+glob.glob(S+'src/safety/*.rs')+glob.glob(S+'src/safety/*/*.rs'):
    p=f if f.startswith('/') else S+f
    if os.path.exists(p): docs.append(open(p,encoding='utf-8').read())
sent=set()
for t in docs:
    t=re.sub(r'<[^>]+>|\[[^\]]*\]\([^)]*\)|`[^`]*`|\{[^}]*\}','\n',t)
    for x in re.split(r'[。\n"“”|]',t):
        x=x.strip(' 　*#-·>'); c=core(x)
        if 9<=len(c)<=46 and len(c)/max(1,len(x))>.75 and not re.search(r'[A-Za-z_]{4,}|//',x): sent.add(x+'。')
T='痰液 膿痰 血痰 結痂 瘡痂 痠痛 抽搐 痙攣 麻痺 瘀斑 瘀青 搔癢 紅疹 蕁麻疹 褥瘡 壓瘡 潰瘍 膿瘍 水腫 腫脹 浮腫 腹脹 脹氣 噁心 嘔吐 嘔血 咳嗽 咳血 喘鳴 哮喘 哮鳴音 呼吸急促 發紺 蒼白 黃疸 盜汗 寒顫 譫妄 嗜睡 躁動 昏厥 眩暈 暈眩 耳鳴 鼻塞 鼻胃管 氣切 氣管內管 導尿管 胸管 引流管 傷口滲液 縫線 拆線 敷料 紗布 繃帶 彈性襪 約束帶 助行器 輪椅 拐杖 便盆 尿壺 尿布 灌腸 腹瀉 便祕 稀便 血便 黑便 解尿困難 血尿 頻尿 尿失禁 殘尿 膀胱訓練 腎臟 肝臟 脾臟 膽囊 胰臟 闌尾 疝氣 痔瘡 骨折 脫臼 扭傷 挫傷 撕裂傷 燙傷 截肢 義肢 石膏 牽引 髖關節 膝蓋 腳踝 腳趾 指甲 手肘 肩膀 鎖骨 脊椎 腰痠 背痛 頸部僵硬 吞嚥困難 嗆咳 喉嚨乾 口腔潰瘍 牙齦 假牙 舌頭 嘴唇乾裂 眼瞼 眼瞼下垂 瞳孔 視力模糊 白內障 青光眼 聽力減退 助聽器 心悸 胸悶 絞痛 心律不整 節律器 靜脈曲張 血栓 栓塞 貧血 瘀血 輸血 過敏 磺胺 盤尼西林 胰島素 抗凝血劑 止痛藥 鎮靜劑 安眠藥 軟便劑 利尿劑 抗生素 類固醇 噴霧 蒸氣吸入 拍背 翻身 擺位 復健 洗澡 擦澡 梳頭 漱口 剪指甲 看護 陪病 探視 哭泣 焦慮 憂鬱 沮喪 失眠 作惡夢 囉唆 嘮叨 啜泣 嘆氣 呢喃 抱怨 拒絕 配合 聆聽 解釋 衛教 簽署 同意書'.split()
P=['病人{a}，{b}後有改善。','本班觀察有{a}，已記錄{b}情形。','主訴{a}與{b}，尚未緩解。','{a}處乾燥，沒有{b}。','家屬詢問{a}，已說明{b}的注意事項。','夜間{a}兩次，協助{b}後入睡。','請下一班追蹤{a}，並留意{b}。','上午{a}，下午{b}，精神尚可。','檢查顯示{a}，待確認{b}。','{a}與前一天相同，{b}減少。','入院時有{a}，目前{b}已消退。','病人表示{a}，不需要{b}。']
rng=random.Random(20261228); gen=set()
while len(gen)<420:
    a,b=rng.sample(T,2); gen.add(rng.choice(P).format(a=a,b=b))
allc=sorted(sent)+sorted(gen); ok=[]
for s in allc:
    c=core(s)
    if not any(c[i:i+6] in ban for i in range(max(1,len(c)-5))): ok.append(s)
rng.shuffle(ok); out=dict(train=ok[:760],dev2=ok[760:860]); json.dump(out,open(D+'corpus.json','w',encoding='utf-8'),ensure_ascii=False,indent=0)
frag=lambda s:sum(1 for t in tok.enc(s) if 0x80<=tok.raw(t)[0]<0xc0)
print('文件句',len(sent),'組合句',len(gen),'可用',len(ok),'調整',len(out['train']),'開發2',len(out['dev2'])); print('半字詞元',sum(map(frag,out['train'])),sum(map(frag,out['dev2'])),'總詞元',sum(len(tok.enc(s)) for s in out['train'])); print(out['train'][:6])

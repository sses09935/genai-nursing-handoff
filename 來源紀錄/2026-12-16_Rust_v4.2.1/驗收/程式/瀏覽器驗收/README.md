# 護理交接班網頁驗收 4.2.1

這份 Rust 命令列工具只測本機合成演練站與靜態圖冊。它使用獨立、全新的資料夾啟動 Apple Silicon 工作站。每次啟動都依站台及資料目錄計算安裝識別，核對工作站的健康狀態，再操作頁面。清除或還原前再驗一次識別碼。工作站測試結束後只清理該次新建的暫存資料。

測試操作、斷言、報表與圖檔雜湊以 Rust 實作。WebKit 與 Chrome 使用已安裝的 Playwright 1.62.1 作為外部瀏覽器驅動，透過 Node 執行隨附的 run-driver，Rust 經標準輸入輸出下達指令。幾何量測與焦點讀取需要頁內 DOM 表達式。測試工具與驅動均不參與護理交班工作站的日常執行。所用傳輸協議隨 Playwright 版本變化，升級驅動後須重驗。

## 建置及執行

在本目錄執行。使用本機既有的 Cargo 快取、Chromium 核心的 Google Chrome 與 Playwright WebKit。PW_NODE_HOME 應同時含有 bin/node 及 node_modules/playwright-core。PLAYWRIGHT_BROWSERS_PATH 指定已安裝 WebKit 的根目錄。一般驗收的 --out 需是尚未建立的新資料夾。另行匯出治理示例時才指定新 JSON 檔名。

```sh
cargo build --release --locked --offline
cargo test --release --locked --offline

./target/release/handoff-webcheck --list
./target/release/handoff-webcheck --fixtures "$SITE"
./target/release/handoff-webcheck --probe "$SITE"
./target/release/handoff-webcheck --site "$SITE" --mode intake --device four --out "$QA_ROOT/對話到交班稿"
./target/release/handoff-webcheck --site "$SITE" --mode audio --device four --out "$QA_ROOT/合成語音報表"
./target/release/handoff-webcheck --site "$SITE" --mode peer --device four --out "$QA_ROOT/互測頁功能"
./target/release/handoff-webcheck --site "$SITE" --mode layout --out "$QA_ROOT/全站版面"
./target/release/handoff-webcheck --site "$SITE" --mode layout --pages extras --out "$QA_ROOT/管理頁附測"
./target/release/handoff-webcheck --site "$SITE" --mode patient-text --out "$QA_ROOT/病況文字附測"
./target/release/handoff-webcheck --site "$SITE" --mode focus --out "$QA_ROOT/觸控焦點"
./target/release/handoff-webcheck --site "$SITE" --mode workflow --out "$QA_ROOT/草稿與紀錄"
./target/release/handoff-webcheck --site "$SITE" --mode handoff --out "$QA_ROOT/交接與轉向"
./target/release/handoff-webcheck --mode gallery --gallery "$GALLERY" --out "$QA_ROOT/圖冊渲染"
./target/release/handoff-webcheck --verify "$QA_ROOT/全站版面"
```

自訂 CARGO_TARGET_DIR 時將執行檔前綴改為該輸出位置。僅對已核准的測試站副本執行。預設連接埠為 19857，可透過 --port 選 19841 至 19865 內的空閒本機埠。--probe 使用 19858 檢查 CSS、JavaScript 介接檔及 WebAssembly 的文件長度與完整內容，分別檢查維持連線和關閉連線。

## 各種模式的範圍

| 模式 | 測試範圍 |
| --- | --- |
| layout | 319 組去重後的寬高，含方向的最簡比例 274 種。每種涵蓋登入、總覽、核對、覆核、範例、來源、待辦、操作紀錄、十床評估、各床評分、成效、試跑、治理、模型補測、備援和後台操作紀錄，等原有 16 個狀態，另含對話來源選擇、逐句核對、錯答、P2 回查、H2 引用、語音示範同意頁、辨識報表、黃金測試集、G09、盲測、互測、治理，共 28 個狀態。兩個引擎都完成時為 17,864 次。 |
| intake | 核對本班日期、時段、13 床交班短句及各床直接可閱讀的病況。逐一切換合成資料，測未同意時只能使用書面來源、含錯誤待校稿、錯答保留及 H1 阻擋。完成核對後用固定範本起草，確認 P2 和 H2 能相互追溯，未回答的問題不納入。每組 17 步。 |
| audio | 先檢查未勾同意不可查看報表，再經示範同意查看 6 句腳本和各句初次辨識結果。若有內嵌 WAV，逐一核對播放器資料 SHA-256、靜音載入的長度及媒體狀態，沒有內嵌音檔時只計報表檢查。此處不重跑語音辨識、不啟動聲音播放。 |
| peer | 在獨立的合成練習副本輸入自動驗收用標記，檢查兩題盲測、未填完兩題前隱藏參考入口、互測和治理的跨頁儲存，另測匯出、匯入預覽、錯誤 JSON、舊題號拒絕、清空和復原。另核對黃金首頁與兩頁進度表的試跑原件下載入口是否符合伺服器實際可用性。每組 18 步。此處僅驗收工具，測試資料不計為第 6 組互測或同學評分。 |
| focus | 按 [WebKit 公布的 Safari 27.1 尺寸](https://webkit.org/blog/18486/) 設定 10 組網頁可用區，加上 320 × 480、568 × 320。逐組測試捲動後的四步提示、核對勾選區及 ISBAR 五欄焦點。 |
| all | 依序執行 layout、focus。 |
| workflow | 每個引擎使用一組手機、一組平板尺寸，各啟動一份全新合成演練資料。測試草稿版本、限分頁的紀錄清除與返回，以及管理者單床和全床清除與還原程序。各組完成的步驟以 steps.jsonl 為準。 |
| handoff | 每個引擎 17 個起始尺寸，每組另起一個臨時工作站。用固定範本起草、回查來源、簽認、承接、登錄待辦與評估，並讀取 Phi 的既有試跑紀錄。每組 14 步，Duo 的 5 個起點各核對 22 次視窗切換，其餘 12 個起點各比對 2 次。兩個引擎合計 268 個狀態保留檢查點，部分相鄰檢查維持原尺寸。按鈕使用模擬觸控並記錄 touchstart，文字和選單用瀏覽器欄位操作。 |
| gallery | 直接開啟指定目錄的 HTML，不執行圖冊自己的網頁腳本，阻擋目錄外的網路請求。標準尺寸為 1366 × 840、375 × 667、844 × 390、820 × 1180、320 × 568。每頁均依瀏覽器的實際處理結果核對圖片解碼、樣式表、可見控制項及整頁寬度。 |

--engine 選用 both、webkit 或 chrome。--sizes 可選 all、recent、duo 或指定一組或多組現有尺寸，例如 382x580,951x585。--pages 可指定 layout 的頁面，例如 history,admin-history，另可用 legacy 查原有 16 個狀態，new 查新增 12 個狀態。--device 適用於 workflow、intake、peer 和 audio。both 為手機與平板各一個直式設定，phone 或 pad 指定其中一種，landscape 只做橫式，four 則兩個方向都納入。narrow 另測 480 × 320、519 × 320 兩個短橫式畫面。--part 只適用 workflow，可選 all、draft、history 或 admin。--shots 可選 sample、all、failed、none。選擇 all 會產生大量原圖。

## 核對條件

`--mode patient-text` 獨立檢查 DEMO-01 核對頁與 EVAL-05 覆核頁，使用相同 319 組尺寸和兩個引擎。進入合成案例後逐一改變視窗尺寸，每次將文件回到頂端，讀取病人摘要、病況和 P2 來源連結各自的文字行框。每一塊文字行框在上、中、下三列沿寬度以不超過 10 CSS px 的間距量測前景命中。原文吻合且未折疊與初始畫面完整可讀分開計算。若有任一欄的行框有部分落在視窗外或前景被擋，僅垂直移動頁面並重新採樣，不展開明細或修改字級。這是對 1,276 個既有情境的另一種量測，與主批的區塊外框讀值分列。`--verify` 會根據各行框的原始邊界和命中紀錄重算，結果保存在 `patientText`。

修正後的操作紀錄頁會在同一筆資料上保留床位焦點外框和其餘文字的行框位置。驗收器以外框寬度與偏移扣除空間後，計算離最近一行字的間距，並由結果檔重新計算一次。互測頁每組另有五次展開與收合。先填 G01，再填 G09、清空 G09、重新填入，接著將 G01 改為空白再填回。每次輸入後皆不透過驗收器捲動，量測輸入欄位是否可見、焦點與上下緣觸控命中，保留移動距離。這些量測由 summary.json 中的 plan.visibilityAudit 辨別。

4.2.1 的七批驗收只接受檢查通過的 4.2.1 測試站。管理台標示的黃金批次仍為 4.2.0，報表 42 列含 36 次主測及 6 次配對測試。前一版的 4.2.0 教學進度檔用來檢查相容性。

管理台首頁、需要處理的床位篩選與六句辨識差異由 `--pages extras` 另列。這三頁共用原先 319 組尺寸，雙引擎共 1,914 次，另存新的結果目錄。一般 `layout` 的 28 狀態和分母不變。逐句差異需勾選查看合成示範的同意欄，這裡不會重跑辨識。

互測頁沿用 18 步。每組附加四次原生 file 控件選檔，包含不支援的版本、同一份 4.2.0 示範先取消再確認，最後匯回 4.2.1 本次進度。檔案交給瀏覽器的 file 控件，並檢查網站預覽、內容保存及管理台四項計數變化。系統的 Finder 選檔視窗未納入模擬。驗收結果中的 `peer-files` 目錄為合成輸入檔和一份刻意設成不相容的測試檔，供 `--verify` 檢查雜湊和版本。

--fixtures 只讀取合成評估資料，將 10 筆 P2 本班病況及 P3 交接短句與獨立基準逐一核對。另 3 床的範例及個案摘要由工作站程式提供，驗收時比對網頁上的實際內容。

總覽檢查 13 床交接短句是否與對照吻合、是否截斷。初進頁面另查 4 個計數的行框是否完整在畫面內，並於數字上、中、下三點測試導覽有無阻擋。讀回的 initialCounters 分引擎與方向列出可見組數及最大超出距離，與一般文字寬度檢查分開判讀。像素差距以行框計，即使行框僅差 1 個像素，字形仍可能完整。病人病況摘要與本班病況應直接顯示，不需展開明細。「已直接顯示」包含垂直捲動後可讀的位置，另外保存欄位是否完整落在當時可用畫面內。解析度、螢幕安全區、工具列和實體鍵盤行為要另以原生裝置驗收。

對話測試採 EVAL-03 含錯誤版本，保留 2 分的本班病況與未嘔吐紀錄。提問本身不等於有答案。一般驗收不開啟麥克風，不送出黃金測試集或語音模型的重新執行要求。網頁可動性、合成測試分數、同學親自互測及真實臨床效果各有不同證據。

試跑紀錄頁先比對 PHI-QUOTE-1.3 是否置頂，再展開 PHI-TW-1.1、PHI-TW-1.0。交接驗收分別從 EVAL-04 三版點回盤尼西林過敏來源，再查 EVAL-05 的「稀便」是否保留。原文、原始回覆、轉人工提示及已成稿的五欄分項核對。收合的固定範本單獨計算，轉人工時仍可供人工參考。

交接途中改變視窗時，先以分頁記憶體內的暫時參照保留當前 document 物件。調整前後都檢查物件身分、完整網址與來源或輸入內容，並記錄 performance.timeOrigin 作為觀察值。每一組另執行一次同網址的真正重載，要求物件身分不同且已儲存的草稿仍存在。--verify 會分列重載對照次數與切換期間觀察到時間差的次數。頁面時間戳單獨改變無法證實發生轉頁。

## 另行匯出治理示例

在隔離的臨時工作站副本，使用 `--mode governance-demo`，並將 `--out` 設為尚未存在的 `.json` 路徑。Chrome 透過治理頁填入六欄合成教學示例，保存網站「顯示 JSON」的原文。WebKit 另開空白進度，檢查匯入、重新載入、其餘 39 欄空白及盲測入口仍隱藏答案。對應的 `.proof` 目錄留存驗收圖與摘要。這六欄描述本機測試及處理提案，未填入同學互測、交班結果或簽認。

## 模型實測須分別明確啟用

一般模式不會自動執行此步驟。只有在另行獲准、已核對模型與示範音檔，且可獨占模型資源時，才在臨時專用測試副本選用 `--mode live3`。此模式須明訂 `--engine chrome` 或 `--engine webkit` 單一引擎，並顯式傳入 `--allow-live T01-G01-G09-ONCE`。只會依序按下 T01 語音重測、G01 和 G09 兩題盲測的表單。每次先確認勾選框尚未勾選，再以合成教學資料進行；三個輸入表單各只允許一個對應的 POST，逾時不會重送。

執行時使用一份全新的暫存工作站進度，留下 before.json、after.json、回應畫面與每筆執行紀錄。同時比較 13 床及修訂號、首次語音報表、黃金批次原件、站台和本機推論程式的一致性。此處的重跑結果不納入正式批次分母。若中途出現錯誤，先查 steps.jsonl 與 summary.json 的 modelRequests，不能直接假設模型尚未執行。

另有單筆交班實測 `--mode fallback1`，也須明訂單一引擎及 `--allow-live DEMO-01-B-ONCE`。此模式在獨立的臨時副本以 DEMO-01 書面來源核對，僅允許 B 模型請求一次。預期「白痰」改為「白痠」會轉人工，確認操作者主動帶回 S 欄的內容及引用均來自原文，其他欄位仍空白。再驗證防止覆寫、復原、重做與重載，確認沒有簽認及發布。若模型回覆改變，須保留該次回覆並重新判讀。兩個模型實測模式均不包含在一般七批驗收。

## 如何讀結果

- summary.json 含執行版本、瀏覽器版本、預期與完成分母、異常及截圖 SHA-256。測試中僅為進度，完成後才會有 passed 欄位。
- measurements.jsonl 逐項列出量測、問題及對應圖檔，results.json 同時收錄摘要和完整量測。steps.jsonl 另記工作流程每一步已完成的檢查。
- 流程未走完、腳本例外、非預期的請求錯誤、圖檔不一致或檢查條件不成立，都須回查原因。長連線 /api/events 在換頁時正常關閉，不列為頁面失敗。
- --verify 不需啟動工作站或瀏覽器。它會交叉核對摘要、逐項結果、流程紀錄、實測寬高、圖檔尺寸及 SHA-256，並列出已完成的各引擎測試數、圖片與觸控檢查點。這項檢查不會重新產生頁面或執行互動。
- 視窗模擬只反映指定寬高與瀏覽器，Safari 真實工具列、系統鍵盤、折疊硬體及原生操作仍需依其測試另行判讀。本工具不提供醫療安全或臨床成效評級。

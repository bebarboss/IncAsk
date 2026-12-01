# IncAsk

แอป Windows สำหรับจัดหมวดหมู่อินซิเดนต์/ทิกเก็ตจากไฟล์ CSV หรือ Excel ด้วย LLM ของบริษัทผ่าน Gateway (LiteLLM)
แล้วสรุปผลเป็น pivot ในแอป — แอปพี่น้องของ [DocAsk](https://github.com/bebarboss/local_notebook)

ข้อมูลทิกเก็ตและผลจัดหมวดอยู่ในเครื่องเท่านั้น (SQLite) ส่งออกไปที่เดียวคือ Gateway ของบริษัทตอนจัดหมวด
และส่งเฉพาะคอลัมน์ที่เลือกเป็น "ปัญหา"

## ไฟล์งาน v2

งานใหม่เป็นไฟล์ `.incask` ไฟล์เดียว (SQLite `format=incask-v2`) ไม่ใช่โปรเจกต์ใน `%APPDATA%\IncAsk\projects`

- **Ctrl+N** สร้างไฟล์ · **Ctrl+O** เปิด · **Ctrl+S** บันทึก · สำเนางานอยู่ที่ `%LOCALAPPDATA%\IncAsk\work`
- สามมุมมอง: **โมเดล** (ตาราง ความสัมพันธ์ ตาราง Analysis) · **ข้อมูล** (ค้นและกรองแถว) · **แสดงผล** (หน้ารายงานและ pivot)
- นำเข้า CSV/Excel เข้าตารางในไฟล์ที่เปิดอยู่ · เพิ่มแถวเมื่อหัวคอลัมน์ตรงกัน และตัดแถวซ้ำตามคอลัมน์คีย์
- แชทในโมเดล/รายงานวางแผนจากคำในเครื่อง งานที่ใช้โทเคนหรือเขียนผลจำนวนมากต้องกดยืนยันก่อน
- **นำเข้าโปรเจกต์เก่า** แปลงไฟล์ SQLite ของ v0.6 เป็น `.incask` (ทิกเก็ต, หมวดหมู่, ผลจัดหมวด) · คำสั่งโปรเจกต์เดิมยังใช้ได้เมื่อไม่ได้เปิดไฟล์ v2

## ติดตั้ง

ดาวน์โหลดจากหน้า [Releases](https://github.com/bebarboss/IncAsk/releases/latest) (หรือ `src-tauri/target/release/bundle/` ถ้า build เอง)

| ไฟล์ | ใช้เมื่อ |
|---|---|
| `nsis/IncAsk_x.y.z_x64-setup.exe` | **แนะนำ** ติดตั้งให้ผู้ใช้คนเดียว ไม่ต้องใช้สิทธิ์ admin (ภาษาไทย) |
| `msi/IncAsk_x.y.z_x64_en-US.msi` | ติดตั้งแบบ silent / ผ่านระบบจัดการเครื่อง: `msiexec /i IncAsk_x.y.z_x64_en-US.msi /qn` |

- ตัวติดตั้งลงทะเบียนไฟล์ `.incask` ให้เปิดด้วย IncAsk (ดับเบิลคลิกได้)
- ตัวติดตั้งยังไม่ได้เซ็นด้วยใบรับรอง — Windows อาจขึ้น "Windows protected your PC" ให้กด **More info › Run anyway**
- ถอนการติดตั้งแล้ว **ข้อมูลใน `%APPDATA%\IncAsk` ยังอยู่** (โปรเจกต์ไม่หาย)
- **อัปเดต**: เปิดแอปแล้วถ้ามีเวอร์ชันใหม่จะขึ้นแถบแจ้ง กด **อัปเดตเลย** แอปดาวน์โหลด ตรวจลายเซ็น ติดตั้ง แล้วเปิดใหม่เอง (ข้อมูลไม่หาย) · ตรวจเองได้ที่ ตั้งค่าโปรแกรม › อัปเดต

## เริ่มใช้งาน (v2)

1. **ตั้งค่าครั้งแรก** — ใส่ชื่อ, Gateway URL, API Key → ทดสอบการเชื่อมต่อ (VPN) → เลือกโมเดลจัดหมวดและโมเดลแชท
2. **สร้างไฟล์ใหม่** (Ctrl+N) หรือเปิด `.incask` (Ctrl+O) · หรือ **ไฟล์ › นำเข้าโปรเจกต์เก่า…** จาก SQLite ของ v0.6
3. **โมเดล** — นำเข้าตาราง CSV/Excel, ลากคอลัมน์เชื่อมตาราง, สร้างตาราง Analysis ผ่านแชทหรือปุ่ม
4. **ข้อมูล** — ดู/กรองแถว, แก้หมวดด้วยมือบนตาราง Analysis
5. **แสดงผล** — วาง Pivot / แผนภูมิ / การ์ด / Slicer บนหน้ารายงาน · F11 เต็มจอ · แชทสั่งจัดวิชวล
6. **บันทึก** (Ctrl+S) · ส่งออก CSV / Excel วิเคราะห์ / รายงาน HTML จากเมนูส่งออก

`npm run dev:mock` เปิด UI ทั้งสามมุมมองโดยไม่ต้องมี Gateway

## การใส่ API Key

ใส่ผ่านหน้า **ตั้งค่าครั้งแรก** หรือ **ตั้งค่าโปรแกรม › Gateway และโมเดล** เท่านั้น
Key ถูกเก็บใน **Windows Credential Manager** (ชื่อ `IncAsk/Gateway`) ฝั่ง Rust เป็นคนแนบ key ตอนเรียก Gateway
ไม่มี key อยู่ในไฟล์ใดๆ, log, ข้อความ error, ไฟล์ส่งออก หรือไฟล์คอนฟิกที่สำรอง — หน้าจอรู้แค่ว่ามี key แล้วหรือยัง และ 4 ตัวท้าย

## รูปแบบไฟล์หมวดหมู่ (Excel / CSV)

| เซอร์วิส | หัวข้อหลัก | หัวข้อย่อย | คำอธิบาย | ตัวอย่าง |
|---|---|---|---|---|
| Internet | การเชื่อมต่อ | เน็ตหลุดเป็นช่วง | ใช้งานได้แต่หลุดเป็นระยะ | เน็ตหลุดทุกคืน |

- หัวคอลัมน์ `เซอร์วิส`, `คำอธิบาย`, `ตัวอย่าง` เป็นคอลัมน์พิเศษ คอลัมน์อื่นทั้งหมดคือ **คอลัมน์หมวด** เรียงจากชั้นบนไปชั้นล่าง (ซ้าย → ขวา) ตั้งชื่ออะไรก็ได้
- ไม่มีคอลัมน์ `เซอร์วิส` = ทั้งไฟล์เป็นของเซอร์วิสเดียว (เซอร์วิสที่เลือกอยู่ หรือชื่อไฟล์ เช่น `Internet.xlsx`)
- หัวข้อชั้นบนที่ merge cell ไว้ (เว้นว่างแถวล่าง) อ่านได้ · แถวซ้ำ/ช่องหมวดว่างจะไม่ถูกนำเข้า · ไม่มีคำอธิบายจะเตือนสีส้ม (AI อาจจัดได้แม่นน้อยลง)
- **ดาวน์โหลดเทมเพลต** ได้จากหน้าตั้งค่าโปรเจกต์ · นำเข้าซ้ำ = แทนที่หมวดของเซอร์วิสนั้นทั้งชุด
- ชื่อเซอร์วิสต้องตรงกับค่าในคอลัมน์เซอร์วิสของไฟล์ทิกเก็ต (หลังตัดช่องว่างหัวท้าย)

## ไฟล์ทิกเก็ต

- `.csv` (UTF-8 มี/ไม่มี BOM, UTF-16, หรือ Windows-874/TIS-620 ที่ Excel ภาษาไทยบันทึก), `.xlsx`, `.xls` — หลายชีตเลือกชีตได้
- วันที่: Excel date, `dd/mm/yyyy`, `d/m/yy`, `yyyy-mm-dd` (มีเวลาต่อท้ายได้) · ปี พ.ศ. แปลงเป็น ค.ศ. ให้เอง · ถ้าอ่านได้ทั้ง วัน/เดือน และ เดือน/วัน แอปจะถาม
- เดือนของข้อมูลมาจากคอลัมน์วันที่ ไฟล์ที่คร่อมหลายเดือนแบ่งให้เอง · ทิกเก็ตซ้ำ (เลขเดียวกัน) ข้ามหรือแทนที่ได้

## ที่เก็บข้อมูล

- `%APPDATA%\IncAsk\app.json` — ค่าโปรแกรม (Gateway URL, โมเดล, ธีม, ฟอนต์ ฯลฯ — ไม่มี key)
- `%APPDATA%\IncAsk\projects\<id>.sqlite` — ฐานข้อมูลหนึ่งไฟล์ต่อโปรเจกต์
- `%APPDATA%\IncAsk\projects\index.json` — รายการโปรเจกต์ ถ้าหายจะสร้างใหม่จากไฟล์ `.sqlite` เอง

## คีย์ลัด

| คีย์ | ทำอะไร |
|---|---|
| Ctrl+O | นำเข้าไฟล์ทิกเก็ต |
| Ctrl+E | ส่งออก |
| Ctrl+F | ค้นหาในหน้าผลลัพธ์ |
| F11 | เต็มจอในหน้าสรุปผล |
| Esc | ออกจากเต็มจอ / ปิดหน้าต่าง |

## สำหรับนักพัฒนา

**ต้องมี:** Node.js 20+, Rust stable (target `x86_64-pc-windows-msvc`), Visual Studio Build Tools (Desktop development with C++), WebView2 Runtime

```powershell
npm install
npm run dev          # เบราว์เซอร์ http://localhost:5173 — mock mode อัตโนมัติ
npm run tauri:mock   # หน้าต่างแอปจริงด้วยข้อมูล mock ไม่ต้องใส่ API key (port 5180)
npm run tauri dev    # แอปจริง ต่อ Gateway จริง
npm run typecheck
npm run build:report # แม่แบบรายงาน HTML → src-tauri/resources/report.html
cd src-tauri; cargo test; cargo clippy --all-targets -- -D warnings
$env:TAURI_SIGNING_PRIVATE_KEY = "$env:USERPROFILE\.tauri\incask-updater.key"; $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
npm run tauri build  # ตัวติดตั้ง MSI + NSIS (+ .sig) → src-tauri/target/release/bundle
```

build ตัวติดตั้งในเครื่องต้องมีกุญแจเซ็นอัปเดต (ข้างบน) เพราะเปิด `createUpdaterArtifacts` ไว้ — ปกติให้ GitHub Actions build แทน (ดู "ออกเวอร์ชันใหม่")

### Mock mode

เปิดเองเมื่อไม่ได้รันใน Tauri หรือตั้ง `INCASK_MOCK=1` — ข้อมูลตัวอย่างทั้งหมด (3 โปรเจกต์, 4 เซอร์วิส, ผลจัดหมวด 3 เดือน,
งานจัดหมวดจำลอง, การใช้งาน Key) **ไม่เรียกเครือข่าย** และ**ไม่ต้องใส่ API key** มีป้าย `MOCK MODE` มุมขวาบน

ตัวช่วยใน URL: `?page=setup|import|classify|results|summary|settings|app|usage`, `?gateway=down` (จำลอง VPN หลุด),
`?budget=high|full` (หลอดงบสีส้ม/แดง) · โมเดล `godev3` ใน mock จำลองกรณีไม่มีสิทธิ์ใช้โมเดล (403)

### ทดสอบ

- `cargo test` — 95 เทสต์: CSV หลาย encoding, หาแถวหัวตาราง, header signature, วันที่ (พ.ศ., serial, กำกวม), รวมข้อความปัญหา,
  ตรวจผล LLM, cache key, งานจัดหมวดทั้งระบบด้วย LLM ปลอม (429, ถามซ้ำ, Gateway ล่ม, pause/resume/cancel), pivot (รวมสัปดาห์/วัน),
  CSV มี BOM, `.incask` ส่งออกแล้วนำเข้า/รวมกลับได้ครบ, รายงาน HTML ไม่มีความลับ, redact, คอนฟิกสำรอง
- `cargo test --release pivot_benchmark -- --ignored --nocapture` — pivot 50,000 ทิกเก็ต × 12 เดือน (เกณฑ์ < 300 ms)
- `cargo test --lib sample_report -- --ignored` — สร้างรายงาน HTML ตัวอย่าง 10,000 ทิกเก็ต ที่ `src-tauri/target/sample_report.html`

### วัดความแม่นกับ Gateway จริง

```powershell
cd src-tauri
cargo run --bin classify_eval -- --tickets <ไฟล์ทิกเก็ต> --taxonomy <ไฟล์หมวดหมู่> [--answers <ไฟล์เฉลย>] [--batch 1,10,20] [--limit 200]
```

อ่าน key จาก Windows Credential Manager (ใส่ผ่านแอปก่อน) — ห้ามใส่ key ทาง argument · ทำงานในฐานข้อมูลชั่วคราว ไม่แตะโปรเจกต์
รายงาน % ถูกต้อง (ถ้ามีเฉลย), % ไม่มั่นใจ, เวลาเฉลี่ยต่อ batch, โทเคนต่อแถว และตัวอย่างที่ผิด 10 แถว

### ออกเวอร์ชันใหม่ (เหมือน DocAsk)

```powershell
npm run release -- 0.2.0
```

สคริปต์เปลี่ยนเวอร์ชันใน `package.json`, `package-lock.json`, `src-tauri/Cargo.toml`/`Cargo.lock` → commit `release v0.2.0` → tag `v0.2.0` → push
แล้ว GitHub Actions ([.github/workflows/release.yml](.github/workflows/release.yml)) จะรันเทสต์, build MSI + NSIS ที่เซ็นแล้ว และสร้าง Release พร้อม `latest.json`
เครื่องที่ติดตั้งไว้จะเห็นอัปเดตตอนเปิดแอปครั้งถัดไป (อ่านจาก `https://github.com/bebarboss/IncAsk/releases/latest/download/latest.json`)

**ตั้งครั้งเดียว**: repo › Settings › Secrets and variables › Actions › New repository secret
ชื่อ `TAURI_SIGNING_PRIVATE_KEY` ค่า = เนื้อไฟล์ `%USERPROFILE%\.tauri\incask-updater.key` (กุญแจนี้ไม่อยู่ใน repo — **อย่าทำหาย**
ถ้าหาย เครื่องที่ติดตั้งแล้วจะรับอัปเดตไม่ได้ ต้องติดตั้งใหม่ด้วยมือ) · repo ต้องเป็น public หรือ Release ต้องดาวน์โหลดได้โดยไม่ต้อง login

### สำหรับ IT

- **อัปเดตในแอป**: ค่าเริ่มต้นชี้ไป GitHub Releases ของ repo นี้ · เปลี่ยนเป็น server ภายในได้ด้วย `$env:INCASK_UPDATE_URL="https://.../latest.json"` ตอน build
  หรือในแอปที่ ตั้งค่าโปรแกรม › อัปเดต · ไฟล์อัปเดตต้องเซ็นด้วยกุญแจคู่กับ `plugins.updater.pubkey` ใน `src-tauri/tauri.conf.json` ไม่งั้นแอปไม่ติดตั้ง
- **Code signing**: ใส่ `bundle.windows.certificateThumbprint` เมื่อมีใบรับรอง
- เครือข่ายบริษัท: ใช้ proxy ของระบบ และใบรับรองจาก Windows certificate store (CA ภายในได้)

## แก้ปัญหาที่พบบ่อย

| อาการ | ตรวจ |
|---|---|
| ต่อ Gateway ไม่ได้ | ต่อ VPN บริษัทแล้วลองใหม่ · ตรวจ Gateway URL และ proxy ของเครื่อง · งานจัดหมวดจะหยุดชั่วคราวเอง กด "ลองต่อ" เมื่อพร้อม |
| 401 | Virtual Key หมดอายุ ผิด หรือถูก revoke — ใส่ key ใหม่ |
| 403 | ไม่มีสิทธิ์ใช้โมเดลนี้ — เลือกโมเดลอื่นแล้วทดสอบใหม่ หรือติดต่อ Admin |
| 404 | Gateway URL หรือชื่อโมเดลไม่ถูกต้อง |
| 429 | เกินโควตา — แอปรอแล้วลองใหม่เอง (สูงสุด 5 ครั้ง) และลดจำนวนคำขอพร้อมกันชั่วคราว |
| ภาษาไทยในไฟล์ CSV เพี้ยน | บันทึกจาก Excel เป็น "CSV UTF-8" หรือใช้ .xlsx · ไฟล์ CSV ที่ IncAsk ส่งออกมี BOM เปิดใน Excel ได้เลย |
| "เซอร์วิส … ไม่มีหมวดหมู่" | ชื่อเซอร์วิสในไฟล์ไม่ตรงกับที่ตั้งไว้ — เพิ่มเซอร์วิสชื่อนั้นแล้วกดจัดหมวด แถวเหล่านั้นจะถูกจัดให้ |
| AI ไม่มั่นใจหลายแถว | เพิ่มคำอธิบาย/ตัวอย่างให้หมวด · แก้ผลด้วยมือ (ใช้เป็นตัวอย่างให้ AI ครั้งต่อไป) · ปรับเกณฑ์ใน ตั้งค่าโปรเจกต์ › สีและการแสดงผล |
| รายงาน HTML ไม่ขึ้นข้อมูล | ใช้เบราว์เซอร์รุ่นใหม่ (Chrome/Edge 80+, Firefox 113+) |
| `npm run dev` ขึ้น port 5173 ถูกใช้ | ปิดโปรแกรมอื่นที่ใช้ port นี้ (เช่น dev server ของ DocAsk) หรือใช้ `npm run tauri:mock` |

ดูการตัดสินใจระหว่างพัฒนาทั้งหมดได้ใน [DECISIONS.md](DECISIONS.md)

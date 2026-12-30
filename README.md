# VASR v2.0 — VALORANT Auto Stretch Res (Rust + Tauri v2)

[Tiếng Việt](#tiếng-việt) · [English](#english)

> Phiên bản viết lại hoàn toàn bằng **Rust + Tauri v2** (không cần Python, không cần .NET, không cần Node.js): 1 file `.exe` native duy nhất (~9.7 MB), RAM chạy nền cực nhẹ, giao diện **Tactical Dark** có GPU animation mượt và đầy đủ Overlay trong game.

---

## Tiếng Việt

> [!IMPORTANT]
> **Lưu ý về True Stretch & phần cứng hỗ trợ:**
> - **NVIDIA + PC (máy bàn):** Đã xác nhận hoạt động ổn định. Tạo độ phân giải custom trong **NVIDIA Control Panel** và bật **Full-screen** ở mục *Adjust desktop size and position*.
> - **Laptop:** Màn hình tích hợp thường chạy qua iGPU nên không hiện mục tạo Custom Resolution / Scaling trên NVIDIA Control Panel. Khuyến nghị **xuất ra màn hình rời** (hoặc bật MUX Switch / dGPU-only nếu máy hỗ trợ) để dùng True Stretch.
> - **Card AMD *(chưa test thực tế)*:** Về lý thuyết vẫn hoạt động vì VASR chỉ đổi độ phân giải Windows qua Win32 API. Bạn có thể tạo res trong **AMD Software: Adrenalin Edition** (`Settings → Display → Custom Resolutions`), hoặc dùng **CRU (Custom Resolution Utility)** rồi chạy `restart64.exe` nếu Adrenalin không cho tạo; sau đó bật **GPU Scaling = ON** và **Scaling Mode = Full Panel** để không bị viền đen.

### Tính năng chính
- **Auto Stretch Res & Log Watcher:** Tự động đổi độ phân giải màn hình qua Win32 API (`ChangeDisplaySettingsExW`) giữa **Match Stretch**, **Lobby Stretch** và **Native Desktop** dựa trên `ShooterGame.log` (`MENUS`, `PREGAME`, `LOADING`, `INGAME`), tự khôi phục độ phân giải gốc khi thoát VALORANT.
- **Phím tắt toàn cục & System Tray:**
  - **`F9`** (mặc định): Đảo nhanh giữa Match Stretch và Native Desktop.
  - **`Ctrl+Shift+O`** (mặc định): Bật/tắt **In-Game Quick Overlay** trong suốt ngay trên màn hình game (khuyến nghị dùng Borderless Windowed).
  - Đóng cửa sổ sẽ tự thu gọn xuống **System Tray** và có cơ chế **Single Instance** (chống mở trùng nhiều tiến trình).
- **OSD Notification (Click-through):** Thẻ thông báo trượt ra ở góc màn hình khi đổi res / chỉnh nhạc / bật tối ưu mà không cướp chuột hay focus game.
- **Desktop Saturation (`COLOR`):** Tăng độ bão hòa màu `100% – 200%` bằng **Windows Magnification API** (`Magnification.dll`), hỗ trợ chế độ **chỉ bật khi VALORANT ở phía trước** (Alt-Tab tự trả màu gốc) và tự khôi phục khi thoát app.
- **System Tuning (`TUNING`):** Kích hoạt **Ultimate Performance Power Plan** (`powercfg` có xác minh readback), chỉnh **CPU Priority (`HIGH`)** và **CPU Affinity** (tách Core 0) cho `VALORANT-Win64-Shipping.exe`.
- **Instalock Agent (Opt-in):** Lưới chọn Agent có ô tìm kiếm, tùy chỉnh delay `0–60s`, tự đồng bộ Agent mới từ `Valorant-API`.
  > *Lưu ý:* Instalock dùng unofficial Riot Client API và tắt mặc định — hãy cân nhắc trước khi sử dụng.
- **Media Controls:** Điều khiển nhạc trực tiếp (`Prev / Play-Pause / Next / Vol- / Mute / Vol+`) qua Win32 `SendInput` cho Spotify, YouTube Music, Chrome, Edge, Firefox...
- **Game Patch & Release Updater (`UPDATE`):** Kiểm tra phiên bản live VALORANT, kiểm tra tương thích `ShooterGame.log`, đồng bộ Agent mới từ `Valorant-API`, và kiểm tra bản phát hành mới trên GitHub Releases.
- **Voice / Text Swap & VNG Paks (`TUNING`, Opt-in):** Tách ngôn ngữ lồng tiếng Agent (16 ngôn ngữ có dubbing + mở khóa `zh_CN` qua `product_settings.yaml`) trong khi giữ text gốc (vd: `en_US`), và xóa/khôi phục 4 file `VNGLogo-WindowsClient.*` (xóa logo VNG 18+ / bật máu cam).
  > *Cảnh báo:* Chạm trực tiếp vào thư mục `ShooterGame\Content\Paks` / Riot Metadata — có rủi ro Vanguard, tự cân nhắc trước khi dùng.

### Hướng dẫn sử dụng nhanh
1. **Đổi độ phân giải & phím tắt:** Chọn `MATCH / LOBBY / NATIVE` ở cột trái. Trong tab `TUNING`, click trực tiếp vào ô hotkey để ghi tổ hợp phím mới (tự động lưu, bấm `ESC` để hủy).
2. **Music HUD Overlay (`TUNING`):** Chọn `In-Game Only` (chỉ hiện khi vào trận `INGAME`, tự ẩn ở Lobby), `Popup 5s` khi đổi bài, hoặc `Always On`.
3. **Voice JP/KR/Khác + Text EN (`TUNING` → Voice/Text Swap):**
   - Để game ở `en_US` → đóng VALORANT → bấm `1. BACKUP TEXT`.
   - Đổi ngôn ngữ trong Riot Client sang `ja_JP` / `ko_KR` (hoặc ngôn ngữ voice muốn dùng) → chờ tải xong → đóng game.
   - Chọn `TEXT = en_US`, `AGENT VOICE = ja_JP / ko_KR` → bấm `2. APPLY SWAP`. (Khôi phục bằng `3. RESTORE TEXT`.)
4. **Voice Tiếng Trung (`zh_CN`) + Text EN:**
   - Backup `en_US` trước như bước trên.
   - Thoát hẳn **VALORANT & Riot Client** (ở System Tray) → chạy VASR bằng **Administrator** → bấm `UNLOCK zh_CN (RIOT YAML)`.
   - Mở Riot Client để tải gói `zh_CN` xong → đóng game → chọn `AGENT VOICE = zh_CN`, `TEXT = en_US` → bấm `2. APPLY SWAP`. (Trả lại YAML gốc bằng `RESTORE RIOT YAML`.)
5. **Xóa Logo VNG 18+ & bật máu cam:**
   - Đóng hẳn VALORANT → bấm `REMOVE VNG LOGO + YELLOW BLOOD` (tự backup 4 file `VNGLogo-WindowsClient.*` trước khi xóa; khôi phục bất cứ lúc nào bằng `RESTORE VNG LOGO`).

### Cách biên dịch (Build từ source)
Yêu cầu trên Windows: **Rust (`rustup`)** và **Visual Studio C++ Build Tools** *(không cần cài Node.js)*.

```powershell
cd src-tauri
cargo build --release
```

File thực thi sau khi build nằm tại `src-tauri\target\release\vasr-driver.exe`.
*(Nên chạy với quyền Administrator nếu bạn muốn dùng tính năng `TUNE GAME` cho VALORANT.)*

---

## English

> [!IMPORTANT]
> **True Stretch & Hardware Compatibility Notes:**
> - **NVIDIA + Desktop PC:** Confirmed working. Create your custom resolution in **NVIDIA Control Panel** and set scaling to **Full-screen** under *Adjust desktop size and position*.
> - **Laptops:** Built-in displays usually route through the iGPU, which hides Display / Custom Resolution options in NVIDIA Control Panel. Using an **external monitor** (or enabling a MUX switch / dGPU-only mode if available) is recommended for True Stretch.
> - **AMD GPUs *(untested)*:** Should work in theory since VASR switches Windows display modes via Win32 API. Create the custom resolution in **AMD Software: Adrenalin Edition** (`Settings → Display → Custom Resolutions`), or use **CRU (Custom Resolution Utility)** + `restart64.exe` if Adrenalin blocks it, then enable **GPU Scaling = ON** and **Scaling Mode = Full Panel** to avoid black bars.

### Features
- **Auto Stretch Res & Log Watcher:** Native Win32 display switching (`ChangeDisplaySettingsExW`) across **Match Stretch**, **Lobby Stretch**, and **Native Desktop** driven by `ShooterGame.log`, automatically restoring native resolution when VALORANT exits.
- **Global Hotkeys, Overlays & Single Instance:**
  - **`F9`** (default): Toggle Match Stretch / Native Desktop.
  - **`Ctrl+Shift+O`** (default): Toggle translucent **In-Game Quick Overlay** (use Borderless Windowed mode).
  - Click-through **OSD notifications** at top-right without stealing game focus.
  - Minimizes cleanly to **System Tray** with **Single-Instance** protection.
- **Desktop Saturation:** `100%–200%` color saturation via the documented Windows **Magnification API** with optional VALORANT focus-only mode and automatic restore on exit.
- **System Tuning:** Unlocks/activates **Ultimate Performance** power scheme and tunes `VALORANT-Win64-Shipping.exe` priority & CPU affinity (Core 0 isolation).
- **Opt-in Instalock:** Dynamic agent catalog synced from `Valorant-API`, search filter, and configurable `0–60s` delay. *(Uses unofficial Riot Client API; disabled by default.)*
- **Universal Media Deck:** Native Win32 media keys supporting Spotify, YouTube Music, and browsers without an external helper process.
- **Patch & Release Updater:** Checks live VALORANT patch version, verifies `ShooterGame.log` marker compatibility, syncs new playable agents, and checks GitHub Releases.

### Build from source
Requirements on Windows: **Rust (`rustup`)** and **Visual Studio C++ Build Tools** *(no Node.js required)*.

```powershell
cd src-tauri
cargo build --release
```

The standalone release binary is output to `src-tauri\target\release\vasr-driver.exe`.

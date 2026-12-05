# vntext

Đọc tiếng Nhật từ visual novel trên Linux, hiện phụ đề/dịch, tra từ và
phát giọng A.I.VOICE2 ngay trên dải nổi.

## Cài và dùng nhanh

1. **[Cài vntext](docs/INSTALL_VI.md):** gói hệ thống Linux/Wayland, Rust, build một lần và thêm vào menu.
2. Mở game tới câu thoại → mở `vntext` → chọn game → **Hiện phụ đề** (game chưa có profile sẽ đọc bằng **MeikiOCR offline**, không cần API key).
3. **Muốn lồng tiếng A.I.VOICE2 (+ Anki):** làm theo [Quickstart A–Z](https://github.com/aquaplatinumberlitz/aivoice2-anki/blob/main/docs/QUICKSTART_VI.md) *(repo private — dành cho người có gói bàn giao)*. Sau khi bật dịch vụ, `vntext` tự nhận cổng kết nối; chỉ cần mở tab **Giọng đọc** → chọn giọng → **Nghe thử**.

`vntext` dùng hoàn toàn độc lập nếu không cần TTS. Dải nổi cần Wayland hỗ trợ
`layer-shell` (KDE Plasma, Sway, Hyprland).

## Đọc tiếp theo việc cần làm

| Bạn cần | Tài liệu |
|---|---|
| Dải nổi, dịch, tra từ, OCR, lệnh và game đã hỗ trợ | [Hướng dẫn sử dụng](docs/USER_GUIDE_VI.md) |
| Giọng đọc, tự đọc, cache và xử lý lỗi TTS | [Client TTS](docs/TTS_CLIENT_VI.md) |
| Hiểu source, sửa profile, thêm engine hoặc port Windows | [Phát triển](docs/DEVELOPMENT_VI.md), [ghi chú engine](docs/engines.md) |
| Kiến trúc ba repo và trách nhiệm | [Kiến trúc](docs/ARCHITECTURE_VI.md) |
| Tìm mọi tài liệu và hồ sơ UI/TTS cũ | [Chỉ mục](docs/README.md) |

## Ba repo liên quan ra sao?

| Repo | Dùng khi nào |
|---|---|
| `vntext` (repo này, public) | Build client đọc game/OCR, dịch, tra từ và phát câu Nhật |
| [aivoice2-anki](https://github.com/aquaplatinumberlitz/aivoice2-anki) *(private)* | Bộ cài backend A.I.VOICE2 + quản lý giọng + addon Anki (MSI/Lang/Voice nhận riêng) |
| [aivoice2api](https://github.com/aquaplatinumberlitz/aivoice2api) *(private)* | Source backend HTTP/worker Wine cho dev; người dùng chỉ cài không cần clone |

Nếu mở link sang hai repo private gặp 404, bạn cần quyền đọc GitHub hoặc dùng
trực tiếp gói `.tar.gz` đã nhận từ bên bàn giao. `vntext` không kèm engine hay
voicebank A.I.VOICE2.

Cấu hình và cache lưu ở `~/.config/vntext`, `~/.cache/vntext` và
`~/.local/share/vntext`. Khi sửa code hoặc test, đọc trước [quy tắc làm việc](docs/PLAN.md).

Tác giả: opus 5.5 & gemini carbon.

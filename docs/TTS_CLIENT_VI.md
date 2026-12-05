# Client TTS vntext

Trang này giải thích cách nối `vntext` với dịch vụ A.I.VOICE2 đã cài và các
giới hạn vận hành phía client. Cài mới trọn bộ backend + Anki + vntext: xem
[Quickstart chung](https://github.com/aquaplatinumberlitz/aivoice2-anki/blob/main/docs/QUICKSTART_VI.md)
*(repo private)*. Cài riêng `vntext`: xem [INSTALL_VI](INSTALL_VI.md).

## Nối backend đã có

1. Mở game và `vntext` theo [USER_GUIDE_VI](USER_GUIDE_VI.md), bấm loa trên dải nổi (hoặc bánh răng → **Giọng đọc**).
2. Nếu dịch vụ được bật bằng bộ cài mới, `vntext` tự đọc địa chỉ từ `~/.config/aivoice2-local/active.json`. Nếu cần trỏ tay (bản cài cũ hoặc cổng riêng), mở **Kết nối nâng cao**, nhập URL rồi bấm **Làm mới giọng**.
3. Chọn giọng → **Nghe thử**, sau đó nghe câu Nhật hoặc đoạn bôi chọn trên dải. Mặc định tự đọc tắt để tránh đè lồng tiếng của game.
4. Anki và `vntext` dùng chung một dịch vụ backend; không tạo thêm service riêng cho `vntext`.

Cấu hình lưu tại `${XDG_CONFIG_HOME:-$HOME/.config}/vntext/tts.json` (endpoint
đã lưu và thiết lập giọng/âm lượng/tự đọc/prepare theo từng game). Client tự
thương lượng capabilities trên `/healthz` và lùi về WAV nếu gặp backend cũ.

## Hành vi và giới hạn

- Một câu pending mới nhất; session/revision giúp loại yêu cầu cũ của đúng
  phiên. Client dừng tiếng cũ khi đổi câu, nhưng native synth đang chạy có
  thể phải hoàn tất trước khi câu mới được tổng hợp.
- Prepare câu hiện tại tối đa 160 ký tự khi bật prepare, tự đọc tắt và game
  có focus. Sau khi bắt đầu nghe, lookahead tối đa 1 đoạn index+1 ngắn.
  Không phân tích đồ thị nhánh, OCR không có đoạn sau; không prefetch menu ▶.
- Streaming PCM tới PipeWire; WAV cache ở backend. vntext không ghi WAV
  tạm ra đĩa; RAM nghe lại giới hạn 32 MiB/120 giây, tối đa 7 bản ghi hiện
  thực. Hết 120 giây là điều kiện không tái dùng, không timer xóa RAM ngay.
- Backend có quota WAV riêng 512 MiB/7 ngày; quota này không tính RAM
  engine/player. Xem API backend để hiểu cache lease và lịch dọn.
- Chỉ cache stream có frame kết thúc thành công; HTTP đóng sớm không đủ.
  Một phần tiếng có thể đã phát trước khi phát hiện lỗi ở cuối stream.

## Test khi sửa client

```bash
cargo test --release --locked tts
```

Test unit không cần game, loa, Wine hoặc translation API. Test live/UI là
một bước riêng: chủ máy mở game, chọn câu mẫu, chuyển câu/giọng và thử
preview/dừng/cache. Không tự mở game, giả chuột/phím hoặc dùng key dịch
để chạy test. Quy tắc làm việc vẫn ở PLAN mục 1–3.

Trống câu Nhật khi mở lại game: xem [engines.md](engines.md), đặc biệt
phần shin/Umineko/Higurashi; đây có thể là extraction, không phải backend.
Backend ready và WAV hợp lệ nhưng vntext im: kiểm pw-play/PipeWire, output
thiết bị, capability và trạng thái generation của câu trước khi sửa worker.

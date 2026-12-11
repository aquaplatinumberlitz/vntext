# Sử dụng vntext

Cài lần đầu: [INSTALL_VI](INSTALL_VI.md). Nối kèm A.I.VOICE2 + Anki:
[Quickstart chung](https://github.com/aquaplatinumberlitz/aivoice2-anki/blob/main/docs/QUICKSTART_VI.md) *(repo private)*.
Tra source/profile và ghi chú port Windows: [DEVELOPMENT_VI](DEVELOPMENT_VI.md).

## Sử dụng

### Bắt đầu nhanh

1. Mở game tới chỗ có thoại.
2. Mở vntext từ menu ứng dụng (hoặc gõ `vntext`).
3. Chọn game rồi bấm **Hiện phụ đề**. Quay lại cửa sổ game để thấy dải nổi.

Danh sách ưu tiên tên cửa sổ game; tên tiến trình và engine nằm ở dòng phụ.
Trạng thái **Trích text trực tiếp** nghĩa là đã nhận ra profile.
**Chưa nhận diện · có thể đọc từ ảnh** chưa khẳng định game không được hỗ trợ:
đợi game nạp xong rồi bấm **Nhận diện lại** cạnh danh sách. Tool tự thử lại
sau mỗi 30 giây khi game chưa nhận ra đang được chọn và launcher đang mở.
Đổi game trong cùng emulator cũng có thể bấm nhận diện lại.

Với Higurashi/Umineko trên Ryujinx, tool còn thử tìm trong vùng shared memory
đã cấp phát nếu lần quét trang nhớ thường không thấy kịch bản hoặc vị trí
đang đọc. Tool ưu tiên kịch bản trong RAM guest thay cho bản sao trong heap
của emulator, để mở lại khi game đang đứng ở một câu vẫn lấy được câu đó.
Việc này xử lý
trường hợp Linux đã bỏ các bảng trang của alias sau một thời gian; có thể mất
thêm vài giây ở lần nhận diện đó. Không cần chuyển sang OCR chỉ vì gặp trường
hợp này.

Với **Ryujinx 1.4+ trên Linux**, trình giả lập mặc định tắt đọc bộ nhớ (`PR_SET_DUMPABLE=0`). Cần chạy Ryujinx kèm cờ `--core-dumps` (ví dụ trong `Ryujinx.sh`) để `vntext` trích text trực tiếp; nếu không, tool sẽ báo rõ tiến trình `non-dumpable` và gợi ý dùng OCR offline.

**Kiểm tra hệ thống** luôn hiển thị ngay dưới danh sách game (thu gọn khi mọi thứ ổn, tự bung khi có vấn đề chặn dải nổi hoặc quyền `ptrace`). Bên trong có nút **Chép thông tin chẩn đoán** để sao chép trạng thái máy, danh sách tiến trình và log gần nhất (không gồm API key hay lời thoại).
**Thiết lập chung** chứa nút **Thêm vào menu ứng dụng**.

Tuỳ chọn tự lưu theo tên ứng dụng: bật dịch, ngôn ngữ đích, nguồn dịch và
mở trang đọc trong trình duyệt. Mặc định dịch sang tiếng Việt bằng Google
nếu chưa có nguồn được cấu hình. Với emulator, thiết lập launcher dùng khóa theo tên tiến trình; bố cục dải nổi, vùng khoanh OCR và thiết lập TTS trên Ryujinx lưu riêng theo Title ID nếu tiêu đề cửa sổ cung cấp ID (tự đọc lại mục `Ryujinx` cũ nếu chưa có cấu hình riêng).

Trang web mặc định ở `http://127.0.0.1:8777`; nếu cổng bị chiếm, tool dùng
cổng local trống và mở đúng địa chỉ mới. Dải nổi vẫn hoạt động.

### Icon khay

vntext có icon chữ `あ` bật ra khỏi màn hình ở khay hệ thống (nền tối `Indigo × Cyan` khi đang nghỉ, tự động bật sáng sang `Sky × Sakura` khi đang theo dõi game). Đóng cửa sổ chọn game chỉ cất nó vào khay.

- **Bấm trái:** hiện cửa sổ chọn game.
- **Chuột phải:** dừng theo dõi game, hoặc thoát hẳn.
- Mở vntext lần nữa sẽ hiện lại cửa sổ đang chạy.

Desktop không có khay thì đóng cửa sổ là thoát.

### Dải nổi

Dải bám theo cửa sổ game và chỉ hiện khi game được chọn. Dải đặt dưới cửa sổ;
nếu thiếu chỗ thì đặt bên trong sát đáy game. Thanh điều khiển và nội dung
nằm trong **một khung nền mờ**, cùng di chuyển và đổi kích thước. Tên người nói, câu Nhật và bản dịch
có phân cấp màu; nguồn text và dịch nằm ở hàng phụ. Đoạn dài có vùng cuộn riêng.
Nhãn **Bản dịch / Nhật / Nhật + dịch** dùng được với mọi ngôn ngữ đích.

Nút **loa nằm ngay bên phải câu Nhật trên dải**, đổi thành nút dừng khi đang
tạo hoặc phát audio. Ở chế độ chỉ hiện bản dịch, loa vẫn ở cạnh câu thoại
và đọc câu Nhật gốc. Chưa chọn giọng thì bấm loa sẽ mở tab Giọng đọc.

Hàng điều khiển trên đầu dải dịu đi khi chuột rời khung, không làm đổi bố cục:

| Nút | Tác dụng |
|---|---|
| Chế độ | Đổi bản dịch, câu Nhật hoặc cả hai; nút ghi rõ chế độ hiện tại. |
| ⋯ | Chỉnh bố cục, chép câu đang hiện, mở OCR, dừng theo dõi game. |
| Bánh răng | Thiết lập Hiển thị, Dịch, Từ điển, OCR và Giọng đọc. |
| Thu gọn (−) | Gấp cả khung thành nút **icon vntext** tại chỗ, cùng hình với desktop/tray; bấm để mở lại, giữ và kéo để dời icon. |

Icon thu nhỏ kéo được ngay, không cần mở Chỉnh bố cục. Kéo ít nhất 4 px
sẽ di chuyển icon; thả sau khi kéo không mở phụ đề. Vị trí icon lưu riêng,
không đổi bề rộng/chiều cao dải. Khi bấm mở, dải hiện gần icon và tự giữ trong
màn hình. **Đặt lại bố cục** xóa vị trí icon đã lưu.

Chiều cao tự động dành đủ chỗ cho câu đã xuống dòng; đoạn dài cuộn bên trong mà
không che hàng nguồn dịch, thông báo hay lịch sử. Vị trí và kích thước dải tự
lưu riêng theo game.

**Chỉnh bố cục:** mở **⋯ → Chỉnh bố cục…** hoặc nút cùng tên trong tab
Hiển thị. Kéo vùng **⠿ Kéo để di chuyển** trên tiêu đề để dời dải; kéo bốn cạnh
hoặc bốn góc để đổi chiều rộng và chiều cao. Thanh **Độ đậm nền** (20–100%) chỉ
đổi độ mờ nền, chữ và nút vẫn giữ độ rõ. Kéo cạnh trên/dưới hoặc góc sẽ chuyển
sang chiều cao cố định (bật lại **Chiều cao tự động** để dải co giãn theo câu).
**Đặt lại** khôi phục vị trí, kích thước và độ đậm nền mặc định; bấm **Xong**
(hoặc thu gọn dải) để khóa bố cục.

Quét chữ Nhật và rê chuột tra từ luôn dùng được. Bôi chọn mặc định không
ghi đè clipboard; chuột phải chọn **Chép
phần đã chọn**. Có tùy chọn **Tự chép phần chữ đã chọn**, tự lưu theo ứng dụng.
Ở chế độ chỉ bản dịch và đang khóa vị trí, vùng trống vẫn cho click xuyên
xuống game; các nút trên dải nhận chuột bình thường.

**Lịch sử:** mặc định là nút nhỏ **Lịch sử · N câu**; bấm để mở các nút
trước/sau, hoặc lăn chuột ngay trên hàng này để xem lại.
Cuộn trong vùng câu thoại chỉ cuộn đoạn dài. Khi xem câu cũ, nhãn ghi rõ
**Lịch sử · số câu/tổng số**. Game chuyển câu không kéo người đọc khỏi lịch
sử; bấm **Về câu mới** để tiếp tục theo dõi. Tool giữ tối đa 200 câu; câu
cũ nhất sẽ rời bộ đệm khi đầy. Khi đang ở câu mới nhất, bấm **Thu gọn** trên
hàng lịch sử để trở về nút nhỏ. Có câu mới trong game không tự phát âm thanh.

**Thông báo:** nằm cạnh câu thoại, có nút đóng riêng. Thông báo lưu/đổi nguồn
thành công tự hết sau 5 giây; lỗi giữ lời giải thích và nút khắc phục.
Thông báo không thay mất câu Nhật/bản dịch, và bản dịch về không xóa vùng
bôi chọn nếu câu Nhật chưa đổi. Chuột phải câu Nhật có **Dịch lại câu này**
cho cả nguồn trích trực tiếp (profile, `watch`) lẫn **MeikiOCR offline**.

**Thiết lập:** tiêu đề và nút đóng hiện ở cả năm tab, nội dung có vùng cuộn
cho màn hình nhỏ. **Esc** luôn đóng bảng. Hiển thị, lựa chọn từ điển và
công tắc OCR áp dụng ngay; API key/model/địa chỉ nguồn dịch chỉ lưu khi bấm
**Lưu cấu hình dịch** hoặc Enter trong ô nhập. Việc chọn một nguồn khác sẽ nạp
cấu hình đã lưu của nguồn đó, nên hãy lưu xong trước khi đổi nguồn.

**Dừng theo dõi game** đóng phiên trích text/dải nổi và dừng TTS; game vẫn chạy.
Muốn chỉ dừng âm thanh, bấm nút loa đang phát/chờ hoặc Dừng âm thanh trong
tab Giọng đọc.

### Nghe tiếng Nhật bằng A.I.VOICE2

Cần dịch vụ A.I.VOICE2 headless đã cài và đang chạy, có voicebank, cùng
`pw-play` (Arch: `pipewire-audio`, Debian/Ubuntu: `pipewire-bin`). Không cần
mở Anki hoặc Editor A.I.VOICE2 khi nghe từ `vntext`.

1. Bấm loa trên dải → tab **Giọng đọc** mở ra, tự tìm địa chỉ dịch vụ (qua `~/.config/aivoice2-local/active.json` hoặc cổng đã lưu) và tải danh sách giọng.
2. Chọn giọng, bấm **Nghe thử**, chỉnh âm lượng riêng của TTS nếu cần. Nếu dùng cổng riêng chưa tự nhận, mở **Kết nối nâng cao**, dán URL rồi bấm **Làm mới giọng**.
3. Đóng thiết lập. Bấm loa để nghe **câu Nhật đang hiện** (kể cả khi đang ở chế độ chỉ hiện bản dịch), hoặc bôi chọn một phần câu Nhật → chuột phải → **Nghe phần Nhật đã chọn**.

Tự đọc mặc định **tắt** vì nhiều game đã có lồng tiếng. Bật **Tự đọc câu Nhật
mới** trong tab Giọng đọc để tự phát khi sang câu mới. Đổi câu sẽ dừng tiếng
cũ và chỉ giữ câu mới nhất; chuyển cửa sổ hoặc đang xem lịch sử sẽ tạm ngưng
tự đọc (vẫn bấm nghe thủ công được). Thiết lập giọng, âm lượng và tự đọc lưu
riêng theo game (trên Ryujinx ưu tiên lưu theo Title ID).

**Chuẩn bị audio trước khi nghe** mặc định bật: tool nạp nóng giọng đã chọn,
chuẩn bị sẵn câu ngắn đang hiện ở nền và dự đoán tối đa 1 câu kế tiếp khi đọc
theo profile (OCR không có đoạn kế tiếp). Audio phát trực tiếp qua luồng PCM
PipeWire ngay từ chunk đầu, đồng thời giữ bộ đệm nghe lại trong RAM (tối đa
32 MiB / 7 câu trong 120 giây). Backend tắt hoặc lỗi không làm gián đoạn trích
text, dịch hay tra từ.

Chi tiết kỹ thuật và xử lý lỗi phía client ở [TTS_CLIENT_VI](TTS_CLIENT_VI.md);
vận hành backend ở [aivoice2api/docs](https://github.com/aquaplatinumberlitz/aivoice2api/tree/main/docs) *(repo private)*.

### Tra từ

Khi dải hiện chữ Nhật, rê chuột lên một từ là nghĩa hiện ra trong khung bên cạnh, trình bày như Yomitan. Động từ và tính từ đã chia (食べさせられた, 高くなかった) được đưa về dạng gốc bằng chính bảng luật của Yomitan; tên viết romaji (Shinjuku) cũng tra được.

Tool không tự tải từ điển nào. Thêm từ điển như sau:

1. Bánh răng → tab **Từ điển** → **Tải từ điển**. Trình duyệt mở <https://yomitan.wiki/dictionaries/>.
2. Tải file zip của từ điển bạn muốn (nên có một từ điển nghĩa và một từ điển tần suất). Không cần giải nén.
3. Bấm **Thêm từ điển…** rồi chọn các file, hoặc kéo thả file zip vào tab.

Mỗi từ điển có công tắc bật/tắt, nút đổi thứ tự (từ điển đứng trước hiện nghĩa trước) và nút xoá. Hỗ trợ từ điển Yomitan định dạng bản 3: nghĩa, tần suất và nhãn; ảnh, cao độ và IPA bị bỏ qua.

Ô **Tra từ bằng** chọn nguồn: "Từ điển trong tool", "Yomitan (Firefox)" hoặc "Tự chọn" (mặc định: có từ điển đã nhập thì dùng nó, chưa có thì hỏi Yomitan của trình duyệt). Dùng Yomitan của trình duyệt cần [yomitan-api](https://github.com/yomidevs/yomitan-api) đã cài, trong Yomitan Settings bật Advanced rồi bật General → Enable Yomitan API, và trình duyệt đang mở.

### Dịch

| Nguồn | `--via` | Key | Model mặc định |
|---|---|---|---|
| Google Dịch | `google` | không cần | |
| Gemini | `gemini` | `GEMINI_API_KEY` | Flash-Lite mới nhất mà API liệt kê |
| OpenAI | `openai` | `OPENAI_API_KEY` | phải ghi |
| DeepSeek | `deepseek` | `DEEPSEEK_API_KEY` | `deepseek-chat` |
| Claude | `claude` | `ANTHROPIC_API_KEY` | `claude-opus-5-5` |
| Server nói kiểu OpenAI (Ollama, LM Studio…) | `local` | không bắt buộc | phải ghi |

- **Nhập key và model:** bánh răng → tab Dịch. Nút "Danh sách" tải danh sách model của nguồn. Tool đang chạy đổi nguồn ngay khi lưu.
- **Các nguồn dùng model** dịch nguyên đoạn kèm 8 đoạn trước làm ngữ cảnh, và mỗi lần gọi dịch luôn 12 đoạn kế tiếp. Bản dịch lưu ở `~/.cache/vntext/<ngôn ngữ>.tsv`, đọc lại không tốn lần gọi nào.
- **Dịch lại:** chuột phải lên câu trên dải → "Dịch lại câu này". Bản dịch mới thay bản cũ, cả trong cache.
- **Đoạn bị bộ lọc chặn:** model từ chối một đoạn (bộ lọc nội dung của Gemini, Claude từ chối) thì tool chia nhỏ lần gọi để tìm đúng đoạn đó, các đoạn khác vẫn được model dịch, còn đoạn đó do Google dịch. Bộ lọc của Gemini đã được hạ hết mức API cho phép.
- **Request treo** quá 90 giây thì bị bỏ và gọi lại, không làm dịch ngừng hẳn.
- **Google Dịch** đi qua cổng không chính thức, dịch từng câu rời không có ngữ cảnh, và không lưu cache. Nó tự thay vào khi nguồn đã chọn thiếu key, và cho riêng câu đang đọc khi nguồn đã chọn lỗi.
- Mới chỉ Gemini và Google được chạy thử thật; các nguồn còn lại viết theo tài liệu API.

### OCR cho game chưa hỗ trợ

Game chưa có profile engine vẫn đọc được bằng hai chế độ trong **bánh răng → tab OCR → Bộ đọc OCR**:

- **MeikiOCR (offline, mặc định):** nhận diện chữ Nhật ngay trên máy qua ONNX Runtime (~100 ms/khung trên CPU), hỗ trợ cả chữ ngang và cột dọc, tự bỏ furigana và nút giao diện nhỏ, tách khung tên người nói khi có.
  - **Không cần API key.** Lần đầu bật sẽ tự tải ba file model (~44 MB) vào `~/.local/share/vntext/ocr/`, về sau chạy hoàn toàn offline.
  - Câu tiếng Nhật đọc được đi thẳng vào luồng chung của tool: tra từ hover, đọc A.I.VOICE2, chọn **bất kỳ nguồn dịch nào** (Google Dịch, Claude, DeepSeek, Gemini, Ollama…), lưu cache `.tsv` và chuột phải *"Dịch lại câu này"*.
- **Gemini Vision (dự phòng):** gửi ảnh xám 4-bit vài KB cho Gemini đọc và dịch luôn trong một lần gọi — hợp với game có font thư pháp hoặc bố cục đặc biệt. Chế độ này cần `GEMINI_API_KEY` ở tab Dịch; nếu model đã lưu không còn tồn tại thì tự chuyển sang Flash-Lite mới nhất.
- **Lần đầu với mỗi game** tool hỏi khung thoại ở đâu: màn hình tối lại, kéo chuột quanh khung thoại. Khoanh lại bất kỳ lúc nào ở **bánh răng → tab OCR → Khoanh lại khung thoại**.

### Game dùng Wayland driver của Wine

Mặc định tool hỏi máy chủ X về cửa sổ game. Trên KDE, nếu sau khoảng hai giây vẫn không có cửa sổ X11 nào của game, nó chuyển sang hỏi KWin:

- **Vị trí và focus:** tool nạp một KWin script báo vị trí cửa sổ về qua D-Bus, và gỡ script khi thoát.
- **Chụp khung thoại:** qua `org.kde.KWin.ScreenShot2`. KWin chỉ cho chương trình đã được khai trong menu ứng dụng, nên phải chạy `vntext install` một lần.
- `VNTEXT_SCREEN=kwin` ép hỏi KWin cho mọi cửa sổ, `VNTEXT_SCREEN=x11` chỉ hỏi X.

Ngoài KDE chưa hỗ trợ cửa sổ Wayland: hãy tắt Wayland driver của Wine để game chạy qua XWayland.

### Dòng lệnh

Cửa sổ chọn game chỉ là lớp vỏ: nó chạy lại chính `vntext` với các tham số dưới đây.

```
vntext auto  <pid|tên> --overlay --translate                 # game có profile
vntext ocr   <pid|tên> --overlay --translate                 # game chưa có profile
vntext watch <pid|tên> <địa chỉ> utf16 --overlay --translate # theo dõi thẳng một địa chỉ câu thoại
vntext auto  ryujinx --web --translate                       # không dải nổi, đọc trên trang web
```

`<tên>` là tên process, khớp một phần và không phân biệt hoa thường. Linux chỉ giữ 15 byte đầu của tên process, nên chỉ cần gõ phần đầu tên file chạy.

| Lệnh | Tác dụng |
|---|---|
| (không tham số) | Mở cửa sổ chọn game |
| `install` | Thêm vntext và icon vào menu ứng dụng, đặt lệnh `vntext` ở `~/.local/bin` |
| `doctor` | Kiểm tra máy có đủ thứ tool cần không, nói thiếu gì và sửa thế nào |
| `auto <pid\|tên>` | Đọc game có profile; tự nhận engine |
| `ocr <pid\|tên>` | Đọc khung thoại từ ảnh chụp (mặc định bằng MeikiOCR offline, hoặc Gemini Vision) |
| `shot <pid\|tên> <file.png>` | Ghi ra đúng tấm ảnh khung thoại mà bộ đọc OCR đang chọn sẽ nhận, để soi khi đọc sai |
| `strings <pid\|tên>` | In mọi chuỗi tiếng Nhật đang có trong bộ nhớ |
| `find <pid\|tên> <chuỗi>` | Tìm địa chỉ một chuỗi đã biết, ở cả ba bảng mã |
| `watch <pid\|tên> <địa chỉ hex> <utf8\|utf16\|sjis>` | Theo dõi một địa chỉ cố định (nhận cả `--overlay`, `--translate`, `--web`) |

| Cờ | Tác dụng |
|---|---|
| `--overlay` | Hiện dải nổi cạnh cửa sổ game |
| `--translate`, `--to LANG` | Dịch, và ngôn ngữ đích (mặc định `vi`) |
| `--via TÊN`, `--model ID`, `--google` | Nguồn dịch và model; `--google` là `--via google` |
| `--web`, `--port N`, `--open` | Phục vụ trang đọc ở `127.0.0.1:8777` hoặc cổng đã chọn; cổng bị chiếm thì tự chọn cổng trống và in địa chỉ thực tế. `--open` mở đúng địa chỉ đó trong trình duyệt |
| `--clip` | Đưa mỗi đoạn vào clipboard (`wl-copy`) |
| `--ocr meiki\|gemini` | Chọn bộ đọc OCR cho phiên này (`meiki` offline mặc định, hoặc `gemini`) |
| `--pick` | `ocr`: khoanh lại khung thoại |
| `--raw` | In text nguyên dạng engine lưu, gồm cả mã điều khiển |
| `--debug` | In mọi lần ô vị trí đổi giá trị; với `ocr`, lưu ảnh vừa chụp vào `~/.cache/vntext/ocr.png` |
| `--min N`, `--all` | `strings`/`find`: độ dài chuỗi tối thiểu, và quét cả vùng chỉ đọc |

### File tool ghi

| File | Nội dung |
|---|---|
| `~/.config/vntext/games.json` | Tuỳ chọn của từng game trong cửa sổ chọn game |
| `~/.config/vntext/overlay.json` | Vị trí, bề rộng, chiều cao tự động/cố định, độ đậm nền, cỡ chữ, màu, chế độ của dải theo từng game |
| `~/.config/vntext/translate.json` | Nguồn dịch, key, model (quyền 0600) |
| `~/.config/vntext/ocr.json` | Bộ đọc OCR đã chọn (`meiki` hoặc `gemini`) |
| `~/.config/vntext/regions.tsv` | Khung thoại đã khoanh cho OCR, theo từng game |
| `~/.config/vntext/lookup.json` | Nguồn tra từ đã chọn |
| `~/.config/vntext/tts.json` | Endpoint A.I.VOICE2 và giọng/âm lượng/tự đọc/prepare theo từng game (mặc định tự nhận từ `~/.config/aivoice2-local/active.json`) |
| `~/.local/share/vntext/dict.sqlite` | Các từ điển đã nhập |
| `~/.local/share/vntext/ocr/` | Ba file model ONNX của MeikiOCR offline |
| `~/.local/state/vntext/vntext.log` | Log chẩn đoán xoay vòng (~64 KB, không chứa API key hay lời thoại) |
| `~/.cache/vntext/<ngôn ngữ>.tsv` | Bản dịch đã có |

## Game đã hỗ trợ

| Game | Engine | Nền tảng | Kết quả |
|---|---|---|---|
| Umineko no Naku Koro ni Saku | Entergram shin | Switch, Ryujinx 1.3.3 | Chính xác từng đoạn, đã kiểm tra |
| Higurashi no Naku Koro ni Hou | Entergram shin | Switch, Ryujinx 1.3.3 | Chính xác từng đoạn, đã kiểm tra |
| 牝教師 1, 2 | BISHOP (BSXScript 3.0) | Windows, Proton-GE qua Faugus | Chính xác từng câu, đã kiểm tra |
| 牝教師 4, Sansha Mendan (bản tiếng Anh) | BISHOP (BSXScript 3.1) | Windows, Proton-GE qua Faugus | Chính xác từng câu, đã kiểm tra |
| 家属～母と姉妹の嬌声, Shihai no Kyoudan (bản tiếng Anh) | BISHOP (BSXScript 3.2) | Windows, Proton-GE qua Faugus | Chính xác từng câu, đã kiểm tra |
| 牝教師 3, 淫獄の放課後 1–2, 隷従の制服, Shihai no Kyoudan 2 (bản tiếng Anh) | BISHOP (BSXScript 3.3) | Windows, Proton-GE qua Faugus | Chính xác từng câu, đã kiểm tra |
| 催眠術2, 催眠術2 URA | BLACKRAINBOW spt | Windows, Proton-GE qua Faugus | Chính xác từng câu, đã kiểm tra |
| 催眠術3, 催眠術4, 催眠術 RE, WIZARDLINKS | MED | Windows, Proton-GE qua Faugus | Chính xác từng khung thoại, đã kiểm tra |
| 極限痴漢特異点 1, 2, 3, NEO và hai bản ハーレム | ArkEngine (Unity, Mono) | Windows, Proton-GE qua Faugus | Chính xác từng khung thoại, đã kiểm tra; khung lựa chọn đã kiểm tra trên bản 3 |
| 聖奴隷学園 1, 2, 3, Saimin Seishidou Secret Lesson (bản tiếng Anh) | YU-RIS (479, 488, 494) | Windows, Proton-GE qua Faugus | Chính xác từng câu, đã kiểm tra |
| VenusBlood Savior, VenusBlood Valkyrie | Ninetail (Unity, Mono 32-bit) | Windows, Proton-GE qua Faugus | Chính xác từng khung thoại, đã kiểm tra (Savior 2.04, Valkyrie 1.04) |
| 封緘のグラセスタ | AGE của Eushully (SYS4) | Windows, Proton-GE qua Faugus | Chính xác từng khung thoại, kể cả khung lựa chọn, đã kiểm tra |
| 信天翁航海録 | Liar-soft (script `.gsc`) | Windows, Proton-GE qua Faugus | Chính xác từng câu, kể cả khung lựa chọn, đã kiểm tra |
| 廃村少女 弐 | Escu:de | Windows, Proton-GE qua Faugus | Chính xác từng trang thoại, đã kiểm tra (kể cả ngay sau khi load save) |
| アマカノ ～Perfect Edition～ | CatSystem2 | Windows, Proton-GE qua Faugus | Chính xác từng lần click, có tên nhân vật chính, đã kiểm tra; chưa làm khung lựa chọn (game chọn trên bản đồ) |
| Game engine khác | chưa có profile | X11 / Wayland (KDE) | Đọc khung thoại bằng MeikiOCR offline mặc định hoặc Gemini Vision (lệnh `ocr` hoặc nút OCR trên dải nổi); đã kiểm tra |

Nhiều hãng dùng chung engine, nên game không có trong bảng vẫn có thể chạy được: cứ mở vntext xem nó có nhận ra không.

## Giới hạn

- **Game chưa có profile đọc từ ảnh khung thoại.** Mặc định dùng **MeikiOCR offline** ngay trên máy (không cần key, đi với mọi nguồn dịch), nhưng chưa dịch trước đoạn kế tiếp và có thể nhận nhầm chữ thư pháp/cách điệu; chế độ dự phòng **Gemini Vision** tốn một lần gọi Gemini mỗi câu.
- **Text động thì không thấy.** Thứ game ghép lúc chạy (tên do người chơi đặt, số liệu trong câu, giao diện chiến đấu) không nằm trong script tĩnh của profile.
- **Chưa bám theo từng lần bấm.** Một đoạn thoại gồm vài câu mà game hiện dần; tool đưa ra cả đoạn ngay khi game tới đó.
- **Tua nhanh có thể sót đoạn**, vì ô vị trí chỉ được đọc mỗi 50 ms.
- **Khung lựa chọn** đã có ở mọi profile trừ shin (Umineko, Higurashi).
- **Dải nổi cần layer-shell**: không chạy trên GNOME. Cửa sổ Wayland của game chỉ được hỗ trợ trên KDE.
- **Bản game mới đổi cấu trúc engine** có thể làm một profile không tìm ra vị trí đọc. Khi đó tool báo không tìm thấy, không hiện sai text.

## So với Textractor và agent

[Textractor](https://github.com/Artikash/Textractor) và [agent](https://github.com/0xDC00/agent) lấy text bằng cách hook vào game lúc nó chạy. vntext đi đường khác: đọc script từ file của game, rồi chỉ nhìn bộ nhớ để biết game đang ở câu nào.

| | Textractor | agent (Frida) | vntext |
|---|---|---|---|
| Cách lấy text | Hook hàm trong process game | Hook hàm trong process game hoặc emulator | Đọc script từ file game, đọc vị trí từ bộ nhớ |
| Can thiệp vào game | Inject DLL | Inject Frida | Không; chỉ đọc từ bên ngoài |
| Thứ nó phụ thuộc | Engine và cách game gọi hàm vẽ chữ | Phiên bản game và phiên bản emulator | Định dạng script và cấu trúc dữ liệu của engine |
| Game được hỗ trợ | Rất nhiều; game lạ vẫn thử được bằng hook chung | Theo danh sách script có sẵn | Chỉ các engine có profile (xem [Game đã hỗ trợ](#game-đã-hỗ-trợ)) |
| Game chưa hỗ trợ | Tự tìm hook hoặc H-code | Viết script hook mới | Viết profile mới bằng Rust |
| Thứ nhận được | Chuỗi tại thời điểm hàm được gọi | Chuỗi tại thời điểm hàm được gọi | Cả đoạn thoại kèm tên người nói, và toàn bộ script |
| Nền tảng | Windows; trên Linux phải chạy trong cùng Wine prefix với game | Windows, Linux, macOS | Linux |

Dự án bắt đầu vì agent dừng hoạt động trên Ryujinx 1.3.3 sau khi emulator chuyển sang .NET 9, và vì đưa Textractor vào từng Wine prefix của từng game trên Linux rất phiền. Cái giá của cách làm này là ít game hơn nhiều, và mỗi engine là một lần dịch ngược. Nếu chơi trên Windows, Textractor vẫn là lựa chọn hợp lý hơn.

## Nguồn tham khảo

- [DCNick3/shin](https://github.com/DCNick3/shin): bản viết lại engine Entergram; nguồn của định dạng SNR, bảng ký tự và cú pháp lệnh.
- [crskycode/BSXScript_Tool](https://github.com/crskycode/BSXScript_Tool): công cụ xuất/nhập text của `bsxx.dat`; nguồn của định dạng BSXScript.
- [GARbro, ArcMED.cs](https://github.com/morkt/GARbro/blob/master/ArcFormats/DxLib/ArcMED.cs): định dạng gói `.med`.
- Bộ công cụ dịch cho engine MED 催眠術3-4-re (`MED.py`, `SCE.py`, https://github.com/aquaplatinumberlitz/saiminjutsu-fudegaki-backrainbow-tools): cách dò khoá và định dạng script.
- [shimamura-sakura/yuri](https://github.com/shimamura-sakura/yuri): bộ dịch ngược và tài liệu định dạng của YU-RIS.
- Bộ công cụ patch tiếng Anh cho 催眠術2 và 催眠術2 URA (https://github.com/aquaplatinumberlitz/saiminjutsu-fudegaki-backrainbow-tools, không rõ tác giả): nguồn của định dạng gói `*_spt.dat` và file `.spt`.
- [0xDC00/agent](https://github.com/0xDC00/agent): text hooker dùng Frida, điểm xuất phát của dự án.
- [Artikash/Textractor](https://github.com/Artikash/Textractor): text hooker phổ biến nhất trên Windows; so sánh ở mục [So với Textractor và agent](#so-với-textractor-và-agent).
- [Kelebek1/Eushully-Decompiler](https://github.com/Kelebek1/Eushully-Decompiler): định dạng script và gói của engine AGE.
- [Love-in-idleness/LiarsoftTool](https://github.com/Love-in-idleness/LiarsoftTool): định dạng gói XFL và script GSC của Liar-soft.
- [Chenx221/EscudeTools](https://github.com/Chenx221/EscudeTools): định dạng gói, database và script của Escu:de.
- [GARbro, ArcINT.cs](https://github.com/morkt/GARbro/blob/master/ArcFormats/CatSystem/ArcINT.cs): gói `.int` (KIF) của CatSystem2 và cách lấy khoá từ file exe.
- [trigger-segfault/TriggersTools.CatSystem2](https://github.com/trigger-segfault/TriggersTools.CatSystem2): định dạng script `.cst` (CatScene) của CatSystem2.
- [yomidevs/yomitan](https://github.com/yomidevs/yomitan): bảng luật chia từ và các bộ tiền xử lý chữ tiếng Nhật mà `src/dict/` dùng lại; cách trình bày popup tra từ.

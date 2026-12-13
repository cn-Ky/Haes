# Haes

Rust ile yazılmış, Windows / macOS / Linux üzerinde çalışan canlı DJ + beat stüdyosu.
Parti ve etkinliklerde kullanılan DJ/beatmaker cihazlarının dijital hali. Kayıt yoktur, her şey canlıdır.

## DJ modu
- 2 deck (A/B), dalga formu, tıkla-sar, BPM tespiti ve beat grid
- Tempo kaydırıcı (±%16), SYNC, CUE, 4 hot cue (sağ tık = sil)
- Beat loop: 1 / 2 / 4 / 8 / 16 vuruş
- Deck başına 3 bant EQ (LOW/MID/HIGH), LP/HP filtre ve ses fader'ı
- Crossfader (eşit güç), master, seviye göstergesi, Echo efekti
- Hazır demo parçalar (House 124, Trap 140, Boom Bap 92) ile hemen dene

- Oto mix: sıradaki parçaya vuruşta başlayan, tempo eşli, bas takaslı geçiş (8/16/32 vuruş)
- Vuruşa kilitli döngü efektleri (Z X C V B N M), 12 yeni ses, toplam 12 hazır ritim

## Stüdyo modu
- 8 pad sampler (Q W E R A S D F), her pad için dahili ses seçimi veya kendi dosyan
- 16 adımlı sequencer, hazır ritimler: House, Trap, Boom Bap
- Zaman çizgisinde şarkı klipleri, playlist (M3U/M3U8) içe aktarma, döngü, takip modu

## Kütüphane
Dahili davul sesleri (Kick, Snare, Clap, Hat, Open Hat, 808, Perc, Stab), demo parçalar
ve kendi klasörünü taratıp parçaları tek tıkla Deck A/B veya Stüdyo'ya yükleme.
Desteklenen formatlar: MP3, WAV, FLAC, OGG, M4A, AAC. Pencereye sürükle-bırak da çalışır.

## Kısayollar
| Tuş | İşlev |
|-----|-------|
| 1 / 2 | Deck A / B çal-durdur (DJ) |
| ← / → | Crossfader (DJ) |
| Space | Oynat / duraklat (Stüdyo) |
| Q W E R A S D F | Pad tetikle |

## Kurulum (release dosyaları)
- **Windows:** `haes-windows-x64.zip` içindeki `haes.exe`. Terminal açılmaz.
- **macOS:** `haes-macos-arm64.dmg` (Apple Silicon) veya `haes-macos-x64.dmg` (Intel). Aç, Haes'i Applications'a sürükle.
  Uygulama imzasız olduğu için ilk açılışta "hasarlı" uyarısı çıkarsa Terminal'de bir kez şunu çalıştır:
  `xattr -cr /Applications/Haes.app` ve ardından sağ tık > Aç.
- **Linux:** `haes-linux-x64.tar.gz` içinde `./install.sh` çalıştır, uygulama menüsünde ikonuyla görünür.

## Derleme
```
cargo run --release
cargo test --release
```
Linux için: `sudo apt-get install libasound2-dev libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev`

## Release yayınlama ve otomatik güncelleme
`git tag v0.7.0 && git push origin v0.7.0` yeterli; `.github/workflows/release.yml` paketleri üretip yayımlar.
Program açılışta son sürümü denetler, yenisi varsa indirip kurar; bir sonraki açılışta geçerli olur.
Güncelleme için depo herkese açık olmalı. Elle derlenen kopyalar güncelleme denetlemez.

## Yol haritası
Kilitsiz ses motoru, pitch korumalı time-stretch (key lock), reverb/flanger, MIDI kontrolcü,
proje kaydetme, beat-quantize sync.

## Lisans
MIT

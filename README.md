# Haes

Rust ile yazılmış, Windows / macOS / Linux üzerinde çalışan canlı beatmaker uygulaması.
Parti ve etkinliklerde kullanılan beatmaker cihazlarının dijital hali: şarkıları yükle,
zaman çizgisinde düzenle, pad ve sequencer ile üstüne çal. Kayıt alma yoktur, her şey canlıdır.

## Özellikler
- Playlist: şarkı ekle ya da sürükle-bırak (MP3, WAV, FLAC, OGG, M4A, AAC)
- Dalga formlu klipler, sürükleyerek konumlandırma (çeyrek beat'e oturur)
- Canlı oynatma, cetvelden atlama, döngü, BPM, master ses
- Şarkı başına ses, mute/solo, hız ve BPM sync
- 8 pad sampler (Q W E R A S D F) + 16 adımlı sequencer

## Kısayollar
| Tuş | İşlev |
|-----|-------|
| Space | Oynat / duraklat |
| Q W E R A S D F | Pad tetikle |

## Derleme
```
cargo run --release
```
Linux için gerekli paketler:
```
sudo apt-get install libasound2-dev libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```
Release derlemesinde Windows'ta terminal penceresi açılmaz.

## Release yayınlama
Etiket gönderince GitHub Actions dört platform için derleyip GitHub Releases'e yükler:
```
git tag v0.1.0
git push origin v0.1.0
```
Çıktılar: `haes-windows-x64.zip`, `haes-macos-arm64.tar.gz`, `haes-macos-x64.tar.gz`, `haes-linux-x64.tar.gz`.

macOS'ta imzasız uygulama ilk açılışta uyarı verir: sağ tık > Aç.

## Yol haritası
Kilitsiz ses motoru, pitch korumalı time-stretch, deck/crossfader, cue noktaları,
MIDI kontrolcü, proje kaydetme, M3U içe aktarma.

## Lisans
MIT

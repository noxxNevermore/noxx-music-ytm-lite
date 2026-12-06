# noxx music

Лёгкий десктопный клиент YouTube Music для Windows, написанный на Rust с интерфейсом на базе `iced`.

---

<img width="960" height="640" alt="image" src="https://github.com/user-attachments/assets/bda1efed-9f34-4f6f-b7ad-df598544021a" />

## Возможности

- **Поиск по YouTube Music** — объединяет официальные треки, видео, ремиксы и каверы без дубликатов (`rustypipe`).
- **Личная библиотека и плейлисты** — синхронизация плейлистов и персональной подборки «Рекомендации для вас», создание плейлистов, добавление и удаление треков через контекстное меню (`...`).
- **Авторизация без OAuth-ограничений** — подключение аккаунта по заголовку `Cookie` (`SAPISID`) или через содержимое `cookies.txt` (Netscape).
- **Очередь и режимы воспроизведения**:
  - приоритетная очередь («Играть следующим») поверх текущего плейлиста/поиска;
  - **Вперемешку** (Shuffle) с сохранением исходного порядка при выключении;
  - **Повтор** (`Выкл` → `Плейлист` → `Трек`) на экране «Сейчас играет» и в нижнем мини-плеере.
- **Тексты песен (LRC)** — подгрузка синхронизированных и обычных текстов через `lrclib.net` с плавной прокруткой и перемоткой по клику на строку.
- **Аудиодвижок и кэширование**:
  - декодирование в выделенном аудиопотоке (`rodio` + `symphonia`: AAC/M4A, Opus, MP3, Ogg, Vorbis) с плавными переходами (fade-in/fade-out);
  - автопропуск недоступных треков с защитой от бесконечной петли ошибок;
  - офлайн-кэш аудиопотоков на диске (до 512 МБ) и кэш обложек (`.img` + предсжатые миниатюры 64×64, LRU в RAM на 80 обложек);
  - история последних 60 прослушанных треков.
- **Интеграция с Windows**:
  - безрамочное окно с кастомными кнопками управления и динамическим размытым фоном под обложку;
  - сворачивание в системный трей при закрытии окна с продолжением воспроизведения в фоне;
  - поддержка системных медиа-клавиш и Windows SMTC (`souvlaki`).

---

<img width="960" height="640" alt="image" src="https://github.com/user-attachments/assets/98b130b4-f33b-4fe3-ac3b-7145e70bc1c2" />


## Технологический стек

- **UI:** `iced` `0.13` (`wgpu` / `tiny-skia`, `svg`, `advanced`)
- **Аудио:** `rodio` `0.21`, `symphonia` `0.5`
- **YouTube / сеть:** `rustypipe` `0.11` (локальный патч в `patches/rustypipe` с флагом `CREATE_NO_WINDOW` на Windows), `reqwest` `0.12`, `tokio` `1`
- **Медиа и система:** `image` `0.25`, `souvlaki` `0.9`, `windows-sys` `0.61`, `mimalloc` `0.1`

---

## Сборка из исходников

### Требования
- Rust (`rustup` + `cargo`)
- На Windows (`x86_64-pc-windows-gnu`): установленный `windres` (MinGW) для вшивания иконки [No-Internet-Connectionmin.ico](No-Internet-Connectionmin.ico) через [build.rs](build.rs); при сборке под `msvc` поддерживаются `rc.exe` / `llvm-rc`.

### Команды

```powershell
# Проверка тестов и линтера
cargo test
cargo clippy --all-targets

# Релизная сборка
cargo build --release
```

Готовый бинарник появится по пути `target/release/ytm-lite.exe`.

---

<img width="960" height="640" alt="image" src="https://github.com/user-attachments/assets/f2ad27e6-5fe9-4e47-b9f7-88bd7ffe7af0" />


## Авторизация и хранение данных

- **Библиотека (плейлисты и рекомендации):** на вкладке «Библиотека» вставьте строку `Cookie` с `music.youtube.com` (должна содержать `SAPISID` или `__Secure-3PAPISID`).
- **Дополнительные CLI-команды `rustypipe`:**
  ```powershell
  ytm-lite.exe login
  ytm-lite.exe cookies path\to\cookies.txt
  ytm-lite.exe logout
  ```

Все пользовательские данные хранятся локально в `%LOCALAPPDATA%\ytm-lite`:
- `auth.json` — куки для библиотеки;
- `history.json` — история прослушивания;
- `covers/` и `audio/` — локальный кэш обложек и офлайн-треков;
- `rustypipe_cache.json`, `bg_snapshot.bin` — кэш `rustypipe` и BotGuard.

---

## Примечания по запуску (`rustypipe-botguard.exe` и VPN)

- Для генерации PO-токенов YouTube приложение использует внешний хелпер `rustypipe-botguard.exe`. Плеер ищет его сначала **рядом с `ytm-lite.exe`** (удобно для portable-сборки), а затем в `%LOCALAPPDATA%\ytm-lite`.
- Если вы используете VPN в режиме раздельного туннелирования (split tunneling по приложениям), добавьте в правила VPN **оба** исполняемых файла:
  1. `ytm-lite.exe`
  2. `rustypipe-botguard.exe`

---

## Структура проекта

```text
├── build.rs                      # Вшивание иконки приложения (.ico) на Windows
├── Cargo.toml
├── patches/rustypipe/            # Патч rustypipe (CREATE_NO_WINDOW для дочерних процессов)
└── src/
    ├── main.rs                   # Точка входа, CLI-команды, конфигурация окна и Executor
    ├── app.rs                    # Состояние, очередь, shuffle/repeat, загрузка обложек
    ├── audio.rs                  # Выделенный аудиопоток (rodio + symphonia)
    ├── audio_cache.rs            # Дисковый кэш аудиопотоков (до 512 МБ)
    ├── cover_cache.rs            # Дисковый кэш обложек и миниатюр .t64
    ├── history.rs                # Сохранение истории прослушивания
    ├── lyrics.rs                 # Загрузка и парсинг текстов (lrclib.net / LRC)
    ├── media.rs                  # Интеграция с Windows SMTC и медиа-клавишами
    ├── tray.rs                   # Системный трей Windows
    ├── ytm.rs                    # Поиск, резолв аудиопотоков и поиск rustypipe-botguard
    ├── ytm_auth.rs               # InnerTube-клиент для библиотеки и плейлистов
    └── ui/
        ├── icons.rs              # Векторные SVG-иконки
        ├── theme.rs              # Палитра, стили glassmorphism и скруглённых контролов
        ├── transition.rs         # Плавный виджет переходов между экранами/вкладками
        └── view.rs               # Интерфейс экранов и мини-плеера
```

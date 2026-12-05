<p align="center">
  <img src="src-tauri/icons/icon.png" width="88" height="88" alt="Manka">
</p>

<h1 align="center">Manka для Windows</h1>

<p align="center">
  <b>Обход DPI, Telegram-прокси и автоподбор стратегий — в одном окне.</b><br>
  Zapret 2 · Zapret legacy · TG WS Proxy · WinDivert
</p>

<p align="center">
  <a href="https://github.com/ivalushin0/Manka-UI/releases/latest">
    <img src="https://img.shields.io/badge/Download-Windows%20x64-2ea44f?style=for-the-badge&logo=windows11&logoColor=white" alt="Скачать для Windows">
  </a>
  <a href="README_EN.md">
    <img src="https://img.shields.io/badge/English-README-5b6577?style=for-the-badge" alt="English README">
  </a>
</p>

<p align="center">
  <a href="https://github.com/ivalushin0/Manka-UI/releases"><img src="https://img.shields.io/github/v/release/ivalushin0/Manka-UI?label=release&color=2ea44f" alt="Release"></a>
  <a href="https://github.com/ivalushin0/Manka-UI/actions/workflows/ci.yml"><img src="https://github.com/ivalushin0/Manka-UI/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/ivalushin0/Manka-UI/releases"><img src="https://img.shields.io/github/downloads/ivalushin0/Manka-UI/total?label=%D1%81%D0%BA%D0%B0%D1%87%D0%B8%D0%B2%D0%B0%D0%BD%D0%B8%D1%8F" alt="Скачивания"></a>
  <a href="https://github.com/ivalushin0/Manka-UI/stargazers"><img src="https://img.shields.io/github/stars/ivalushin0/Manka-UI?label=%E2%98%85" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5b6577" alt="MIT"></a>
</p>

<p align="center">
  <img src="docs/screenshots/home.png" width="880" alt="Главный экран Manka">
</p>

> **Скачивайте только с GitHub.** У проекта нет других сайтов, зеркал на файлообменниках и
> «репаков». Если Manka предлагают скачать в другом месте — это не мы.

Manka — десктопная версия [Manka для Android](https://github.com/ivalushin0/manka).
Приложение ничего не подменяет в сети само: оно управляет официальными движками
(`winws2.exe`, `winws.exe`) и прокси `tg-ws-proxy-rs`.

В 0.7.0 — единый экран **«Подбор и стратегии»**: один общий автоподбор сам
выбирает стратегию для всего интернета и выносит сервисы вроде Discord и
X/LinkedIn в отдельные профили. Компоненты и журнал переехали в настройки.

## Что умеет

| | |
|---|---|
| 🚀 **Обход DPI** | Запуск `winws2`/`winws` от администратора, статус, uptime, логи. |
| 🧭 **Сторож стратегии** | Раз в 15 минут проверяет, что обход ещё открывает сайты. При деградации сам запускает переподбор и применяет лучшую стратегию. |
| 🩺 **Диагностика** | Одна кнопка: права, конфликты с GoodbyeDPI и другими обходами, драйвер WinDivert, целостность файлов, порты, автозапуск. Экспорт архива для issue — секреты вырезаются. |
| 🧩 **Компоненты как плагины** | Официальный [zapret-win-bundle](https://github.com/bol-van/zapret-win-bundle) и [tg-ws-proxy-rs](https://github.com/valnesfjord/tg-ws-proxy-rs) ставятся из первоисточников, с проверкой SHA256 и откатом. |
| 🎯 **Автоподбор** | Один прогон проверяет все встроенные сервисы и сам делит результат: общая стратегия + отдельные профили для тех, кому нужна другая. Discord проверяется по WebSocket-гейтвею (`101`), YouTube — по реальным `rr*.googlevideo.com`, Instagram — по WebP-файлам CDN. |
| 🎨 **Темы** | Aurora (тёмная) и Clay (светлая): один и тот же интерфейс, переключатель в шапке и в настройках. |
| 🧱 **Режимы обхода** | «По списку» — только заблокированные домены; банки, игры и Госуслуги идут напрямую. «Весь трафик» — для редких сайтов. |
| 📚 **Списки доменов** | Встроенный список + автообновление внешних списков с зеркалами. `manka-exclude.txt` защищает банки, AI-сервисы и удалённый доступ от лишней подмены TLS. |
| ✈️ **Telegram-прокси** | Локальный MTProto-прокси на `127.0.0.1:1443`, ссылка `tg://`, проверка Cloudflare-маршрутов. Работает отдельно от обхода. |
| 🗂 **Трей и автозапуск** | Закрытие в трей, серая иконка при неработающем обходе, меню управления. Задача планировщика запускает Manka при входе без UAC. |
| 🌍 **Три языка** | Русский, English, українська. |

## Что нового в 0.7.0

- **Один автоподбор вместо ручного перебора.** Общий прогон проверяет каждый
  встроенный сервис и сам выбирает: что оставить на общей стратегии, а что
  вынести в отдельный профиль. Discord проверяется настоящим WebSocket-
  рукопожатием с `gateway.discord.gg` (ожидается `101`), а не HTTP-ответом.
- **Вкладка «Сервисы».** Слева — сервисы на общей стратегии, справа —
  «Отдельные профили» с выбранной стратегией и процентом. У каждой ссылки
  видно `1/1`, HTTP-код и задержку; проверка запускается по кнопке «Ссылки».
- **Один клик «Применить разделение».** Собирается один шаблон `winws2`:
  общая стратегия плюс узкие TLS-профили для Discord, «Общих сайтов» и своих
  сайтов. Остальной трафик не затрагивается.
- **Компоненты и журнал — в настройках.** Меню стало короче: Главная,
  Подбор и стратегии, Telegram, WARP, Монитор, Диагностика, Настройки.
- **Списки без пересечений.** Instagram и Facebook убраны из «Общих сайтов»,
  `fbcdn.net` закреплён за Facebook, добавлен `discordapp.io`. Тесты проверяют,
  что hostlist и exclude не перекрываются, а группы целей не делят URL.
- **Медиа-проверки сохранены.** YouTube проверяется по реальным видео-edge,
  Instagram — по WebP, PAC по-прежнему оставляет медиа-CDN напрямую.

## Скриншоты

Скриншоты сделаны в окне 1180×800.

| Простой режим · Aurora | Простой режим · Clay |
|:---:|:---:|
| ![Простой режим](docs/screenshots/home.png) | ![Светлая тема Clay](docs/screenshots/home-light.png) |

| Автоподбор с разделением сервисов | Сервисы: общая и отдельные |
|:---:|:---:|
| ![Автоподбор](docs/screenshots/advanced.png) | ![Сервисы](docs/screenshots/services.png) |

| Настройки |
|:---:|
| ![Настройки](docs/screenshots/settings.png) |

## Быстрый старт

1. **Скачайте** установщик со [страницы релизов](https://github.com/ivalushin0/Manka-UI/releases/latest).
2. **Установите** и запустите Manka. На запрос UAC ответьте «Да» — без этого WinDivert не загрузится.
3. Нажмите **кнопку питания** на главном экране. Если стратегия не подходит вашей сети —
   откройте **Автоподбор** и нажмите «Запустить подбор».

Установщик ставит всё в одну папку, выбранную при установке (по умолчанию
`C:\Program Files\Manka`): саму программу и рядом — папку `data` с компонентами, списками,
настройками и журналами. Ничего не разбрасывается по профилю пользователя.

## Как это работает

```text
  браузер / приложения
          │
          ▼
   WinDivert (драйвер)  ◄── правила Zapret 2 / Zapret
          │
          ▼
   провайдер без DPI-блокировок
```

Один DPI-движок активен одновременно. Telegram-прокси работает отдельно и может быть
включён вместе с обходом. Списки доменов определяют, к каким сайтам применять десинхронизацию,
а `manka-exclude.txt` — к каким не применять никогда.

<details>
<summary><b>Безопасность</b></summary>

- **Проверка загрузок.** TG WS Proxy и наборы стратегий проверяются по SHA256-дайджесту,
  который GitHub публикует для каждого ассета; несовпадение = установка отменяется.
  Бандл Zapret скачивается по иммутабельному URL конкретного коммита.
- **Контроль целостности.** Хэш установленных `winws2.exe`/`tg-ws-proxy.exe` записывается
  при установке; «Доктор» сверяет его повторно и заметит подмену файлов.
- **CSP и валидация IPC.** В WebView включён строгий Content-Security-Policy, все команды
  бэкенда валидируют вход.
- **Подписанные обновления.** minisign через `tauri-plugin-updater`; приватный ключ не покидает
  машину разработчика и GitHub Secrets.
- **Атомарная запись настроек** (`MoveFileEx` с `WRITE_THROUGH`): сбой питания не оставит
  обрезанный `settings.json`.

### Антивирус ругается — это нормально?

WinDivert и `winws.exe` исторически детектируются некоторыми антивирусами как
«HackTool/Riskware» — так же реагируют на GoodbyeDPI, zapret и их GUI. Manka скачивает эти
файлы только из официальных репозиториев и проверяет контрольные суммы. Если сомневаетесь —
соберите Manka из исходников и сравните хэши.

### Kaspersky удаляет файлы — что делать?

Kaspersky (и некоторые другие антивирусы) может **удалить установщик, Manka.exe или
`winws2.exe`** — целиком или по частям. Причины:

1. `winws2.exe` (zapret) публично детектируется Kaspersky как `Riskware`/`VHO:Win32.Sdum` —
   из-за драйвера WinDivert, который перехватывает трафик. Это известная реакция на все
   инструменты семейства zapret/GoodbyeDPI, а не признак заражения.
2. Поведенческий анализ: Manka скачивает и запускает исполняемые файлы, управляет службами
   и автозапуском — по совокупности похоже на «даунлоадер». С версии 0.4.6 вся периодическая
   работа выполняется через нативные Win32 API без скрытых PowerShell-скриптов, что снижает
   число срабатываний, но не убирает детект самого `winws2.exe`.
3. Установщик и приложение не подписаны сертификатом — репутация у антивируса нулевая.
4. **Почему исчезает всё приложение.** Обнаружив «заражённый» файл, Kaspersky считает
   подозрительной всю папку: карантин/«лечение» забирает `winws2.exe`, `WinDivert64.sys`
   и соседние файлы, включая `Manka.exe`. Поэтому папка может пропасть целиком — исключения
   нужно добавить **до** установки компонентов. Мастер первой настройки и «Доктор» сами
   находят Kaspersky и показывают точные папки для исключений.

Как починить (один раз):

1. Kaspersky → **Настройки → Угрозы и исключения → Указать доверенную зону** и добавьте:
   - папку установки `C:\Program Files\Manka` — в ней лежит и программа, и все данные,
     достаточно одной папки;
   - при желании — сам установщик перед запуском.
2. Если файлы уже удалены: **Отчёты → Карантин/Угрозы** → восстановите их и сразу добавьте
   исключения выше, затем переустановите компоненты на вкладке «Компоненты».
3. Помогите убрать ложное срабатывание для всех: отправьте файл на проверку
   [Kaspersky VirusDesk](https://virusdesk.kaspersky.com) (как false positive для
   `winws2.exe` / `Manka.exe`).

</details>

<details>
<summary><b>Где лежат данные</b></summary>

Всё — в папке установки: `<папка установки>\data` (по умолчанию
`C:\Program Files\Manka\data`):

```text
settings.json        настройки
presets.json         свои и авто-стратегии
components\          zapret\<version>, tgws\<tag>, current.json
kits\<store_id>\     распакованные наборы CDPI
lists\               hostlist/ipset (включая manka-exclude.txt)
logs\                app.log, engine.log, tgws.log
results\history.json история автоподборов
store-index\         снимок CDPIUI-Store
```

При первом запуске новой версии данные из старого `%LOCALAPPDATA%\MankaData` автоматически
переезжают в папку установки. Для переноса на другой ПК достаточно скопировать папку `data`
целиком; путь можно переопределить переменной `MANKA_DATA_DIR`. Полное удаление без остатка —
кнопка «Удалить Manka полностью» в настройках: она откатывает все изменения (автозапуск,
драйвер WinDivert, системный прокси) и запускает деинсталлятор (он удаляет и `data`).

</details>

<details>
<summary><b>Сборка из исходников</b></summary>

Требуется: Windows 10/11 x64, Rust (MSVC), Node.js 20+, WebView2, Visual Studio Build Tools + Windows SDK.

```powershell
npm install
cd app; npm install; cd ..

# установить компоненты и активировать встроенную стратегию
cargo run -p manka-core --example setup

# запуск приложения
.\node_modules\.bin\tauri.cmd dev
```

Если папка проекта синхронизируется облаком (OneDrive, pCloud и т.п.), задайте каталог сборки вне синхронизации:

```powershell
$env:CARGO_TARGET_DIR="$env:LOCALAPPDATA\manka-target"
```

Сборка установщика:

```powershell
.\node_modules\.bin\tauri.cmd build
# target\release\bundle\nsis\Manka_<version>_x64-setup.exe
# target\release\bundle\nsis\latest.json (манифест обновлений)
```

</details>

<details>
<summary><b>Обновления через GitHub</b></summary>

Manka проверяет и устанавливает обновления из GitHub Releases (`tauri-plugin-updater`).

1. В приложении: **Настройки → Обновления Manka** → репозиторий уже заполнен как
   `ivalushin0/Manka-UI`; при форке укажите свой в формате `owner/repo`.
2. В настройках репозитория на GitHub добавьте секреты Actions:
   - `TAURI_SIGNING_PRIVATE_KEY` — содержимое файла `%USERPROFILE%\.manka\updater.key`;
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` — пусто, если ключ без пароля.
3. Поднимите версию в `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `app/package.json`,
   `package.json` и создайте тег:
   ```powershell
   git tag v0.4.2
   git push origin v0.4.2
   ```
4. Workflow соберёт NSIS-установщик, подпишет его и создаст черновик релиза с `latest.json`.
   Публичный ключ уже прописан в `src-tauri/tauri.conf.json`.
   Приватный ключ **не коммитьте**.

</details>

<details>
<summary><b>Структура репозитория</b></summary>

```text
app/                     Svelte 5 + Vite UI (i18n: ru/en/uk)
src-tauri/               Tauri v2 shell: команды, трей, автозапуск, сторож
crates/manka-core/       модели, провайдеры компонентов, каталог стратегий, runner,
                         пробы, автоподбор, диагностика, списки, сторож
crates/manka-core/tests  smoke-тест с реальными загрузками
crates/manka-core/examples setup, autoselect_smoke
docs/                    архитектура, форматы данных, списки
```

</details>

<details>
<summary><b>CI/CD и ограничения</b></summary>

- **CI**: на каждый push/PR — `cargo fmt --check`, `clippy -D warnings`, тесты ядра,
  `svelte-check`, сборка фронтенда; еженедельно — `cargo audit` / `npm audit`.
- **Release**: по тегу `v*` собирает NSIS-установщик, подписывает артефакты и создаёт
  черновик релиза с `latest.json`.

Ограничения текущей версии:

- **YouTube-видео** на некоторых провайдерах требует `ALT12` или WARP: CDN
  `rr*.googlevideo.com` может резаться по IP, хотя страница YouTube открывается.
- **X/Twitter** на тестовой сети без WARP остаётся чёрным; через WARP открывается.
  Instagram при этом работает обычным обходом.
- Нет службы `SYSTEM`: движок запускается из процесса приложения (нужен один UAC при старте,
  если приложение не запущено планировщиком).
- Windows-порт не управляет DNS/hosts, исключениями приложений и «прокси для приложений» (Xray).
- Кроссплатформенность не проверялась: код Windows-first.

</details>

## Документация

| Документ | О чём |
|---|---|
| [docs/DESKTOP.md](docs/DESKTOP.md) | устройство десктопного приложения |
| [docs/DATA.md](docs/DATA.md) | форматы данных и файлов |
| [docs/LISTS.md](docs/LISTS.md) | как работают списки обхода и исключений |
| [docs/ARCHITECTURE-PROPOSAL.md](docs/ARCHITECTURE-PROPOSAL.md) | исходный дизайн-док |

## Лицензии

Код Manka — MIT. Компоненты распространяются отдельно: zapret/zapret2 (MIT),
tg-ws-proxy-rs (MIT), CDPIUI-Store и наборы — по лицензиям их авторов.

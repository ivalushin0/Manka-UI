# Правила работы над Manka

Этот файл — обязательный чек-лист для людей и агентов, которые меняют проект.

## 1. Всё комментируем

- **Релиз без комментария не выпускаем.** У каждого релиза на GitHub должны быть
  человеческие release notes: что исправлено, что добавлено, как обновиться и какие есть
  ограничения. Шаблонная строка «сборка версии X» комментарием не считается.
- Заметки хранятся в `.github/release-notes/<tag>.md` (например, `v0.4.2.md`) и
  подставляются в черновик релиза workflow. Если файла нет — сборка релиза падает.
- В коде комментарий объясняет **почему**, а не «что»: неочевидные решения, обходные пути,
  причины исключений в списках и особенности поведения Windows.
- В коммите заголовок = версия и суть (`0.4.2: fix YouTube sign-in`), тело = причина,
  эффект и миграция для существующих установок.
- Если меняется поведение, списки, стратегии или формат данных — обновите `docs/`:
  `docs/LISTS.md`, `docs/DESKTOP.md`, `docs/DATA.md`.
- Скриншоты для README — в `docs/screenshots/`. Секреты, ключи, `tg://`-ссылки и токены
  на скриншотах обязательно замазываются.

## 2. Версии и релиз

1. Поднять версию во всех местах:
   - `package.json`
   - `app/package.json`
   - `src-tauri/tauri.conf.json`
   - `src-tauri/Cargo.toml`
   - `crates/manka-core/Cargo.toml`
   - `Cargo.lock` обновится при сборке.
2. Проверки перед тегом:
   ```powershell
   npm --prefix app run check
   cargo fmt --all
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test -p manka-core
   ```
3. Собрать установщик:
   ```powershell
   $env:CARGO_TARGET_DIR="$env:LOCALAPPDATA\manka-target"
   $env:TAURI_SIGNING_PRIVATE_KEY="$env:USERPROFILE\.manka\updater.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD=''
   npm run tauri build -- --bundles nsis
   ```
4. Создать `.github/release-notes/v<version>.md` с заметками.
5. Закоммитить, запушить `main`, создать и запушить тег:
   ```powershell
   git add -A
   git commit -m "<version>: <суть>"
   git push origin main
   git tag v<version>
   git push origin v<version>
   ```
6. Дождаться workflow **Release**, проверить ассеты (`latest.json`, установщик, `.sig`)
   и опубликовать черновик:
   ```powershell
   gh release edit v<version> --draft=false
   ```
7. Скопировать установщик в папку для второго ПК:
   `D:\Работа Nordfox\Работа\a.Личное\Manka-UI\`.

## 3. Списки доменов

- `manka-hostlist.txt` — что **обходить**; `manka-exclude.txt` — что **не трогать**.
- `--hostlist-exclude` имеет приоритет над `--hostlist`. Если домен попал в оба списка,
  обход к нему не применяется.
- `accounts.youtube.com` должен быть в hostlist и **не** в exclude: через него завершается
  вход в Google-аккаунт на YouTube, и провайдер его режет.
- Не добавляйте в exclude домены, которые провайдер блокирует: исключение = «работает без
  обхода», а не «не трогать вообще».
- После правок списков проверьте вживую: `curl.exe -sS -o NUL -w "%{http_code}" <url>`.
- Подробности и источники — в `docs/LISTS.md`.

### IP-блокировки Meta (WhatsApp, Instagram)

- Провайдер отдаёт для `web.whatsapp.com`, `*.whatsapp.net` и `www.instagram.com`
  адрес, где TCP открывается, а TLS висит. Это блокировка по IP — DPI её не лечит.
- Для них работает локальный PAC + CONNECT (`src-tauri/src/whatsapp_media.rs`),
  который ходит на проверенный Meta-edge, сохраняя SNI.
- Edge выбирается TLS-рукопожатием **и** HTTP-ответом (`HEAD`, 2xx/3xx), а не
  первым ответом DNS: первый ответ часто и есть заблокированный адрес.
- PAC покрывает `whatsapp.com`, `whatsapp.net`, `instagram.com`;
  `cdninstagram.com`, `fbcdn.net` и `*.fna.whatsapp.net` идут напрямую — у этих
  медиахостов свой сертификат/подпись URL.
- Обязательно включайте `ProxyEnable=1` вместе с `AutoConfigURL`: без него
  WinINET/Chrome PAC игнорируют (именно так Instagram «не грузился», хотя
  прокси работал). Снимайте его при выходе только если `ProxyServer` пуст.
- Без проверенного края реестр не трогайте вообще (standby); фоновая
  перепроверка включает/выключает PAC сама. Не убирайте её: провайдер
  блокирует IP динамически.
- Зонды (`probe.rs`, автоподбор/сторож) обязаны мерить те же пути, что и
  браузер: Meta-хосты идут через `probe::set_meta_proxy`. Прямые замеры
  дают 0% на всех стратегиях и ложное «профиль не подобран».

## 3.1 Каталог CDPI и мастер первого запуска

- Мастер на шаге «Списки и стратегии» вызывает `setup_fetch_all`:
  `lists::update` + `store::install_all` (все `configlist`/`lsubscription`).
- Устаревшие наборы добавляются в `store::REMOVED_KITS` (скрываются из
  каталога, а неиспользуемые установленные копии удаляются `prune_removed`
  при старте). Так удалён `CSZEFL002` (Zapret-Discord-Youtube v1, winws.exe):
  Flowseal 2.0.0 перешёл на zapret2, его набор — `CSZEFL004`.
- `parse_kit` обязан принимать все варианты meta из паков: `IC:`/`UC:` и
  «prepared»-версии `pIC:`/`pUC:` (Flowseal 2.0.0 ships `pUC:v1.0`).

## 4. Стиль UI

- Главный экран должен оставаться компактным: hero, текущий профиль, тонкая плашка
  Telegram-прокси. Не возвращайте блок «Установленные движки DPI».
- Уведомления об обновлении: тост один раз на версию + «горящая» карточка на главном экране.
- Интерфейс на трёх языках: `app/src/lib/i18n.svelte.ts` (`ru`, `en`, `uk`). Новые ключи
  добавляются во все три словаря.
- Проверять `npm --prefix app run check` и вёрстку при 780×520 и 1180×800.

## 5. Безопасность

- Не коммитить `%USERPROFILE%\.manka\updater.key`, токены, секреты прокси и реальные
  `tg://`-ссылки.
- Скачиваемые компоненты проверяются по SHA256; не ослабляйте проверки.
- Команды бэкенда валидируют вход; не добавляйте команды без валидации.

## 6. Никаких консольных окон

Manka — GUI-приложение. Любой дочерний консольный процесс без `CREATE_NO_WINDOW`
показывает чёрное окно CMD, забирает фокус и сбрасывает таймер простоя Windows.

- Запускать `powershell`, `netstat`, `tasklist`, `taskkill`, `schtasks`, `reg`,
  `sc`, `tg-ws-proxy --check` и любые другие консольные утилиты **только** через
  `manka_core::util::hidden_command` или `manka_core::util::hidden_tokio_command`.
- Не использовать `std::process::Command::new` / `tokio::process::Command::new`
  для консольных программ напрямую.
- GUI-программы (`explorer`, браузер) можно запускать обычным способом.
- Проверка перед релизом: при старте, открытии Telegram, проверке прокси и работе
  с портом не должно появляться ни одного окна CMD.

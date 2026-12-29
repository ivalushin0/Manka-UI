# Manka для Windows — архитектура и состояние

Актуализировано 14.12.2026 под версию 0.10.1.

## 1. Что реализовано

| Блок | Состояние |
|---|---|
| Tauri v2 + Svelte 5 UI, простой/расширенный режим, i18n (ru/en/uk) | ✅ |
| Своя шапка окна, карточки компонентов, Telegram только при установленном клиенте | ✅ |
| Установка/обновление/откат Zapret (winws2 + winws) | ✅ |
| Установка/обновление/откат tg-ws-proxy-rs | ✅ |
| Верификация загрузок: SHA256-дайджесты GitHub, пиннинг Zapret по коммиту | ✅ |
| Контроль целостности установленных бинарников (хэш при установке → сверка в «Докторе») | ✅ |
| Каталог встроенных стратегий (Windows) + прямой порт Flowseal General/ALT10–14 | ✅ |
| Игровой фильтр (TCP/UDP-порты) и IPSet (`--ipset`) | ✅ |
| Монитор скорости и активности процессов | ✅ |
| Автозапуск обхода для выбранных приложений (по процессу) | ✅ |
| Импорт наборов CDPIUI-Store (`IC:`/`UC:`) | ✅ |
| Рендер аргументов winws/winws2, переменные, опции, `$LOCALCONDITION` | ✅ |
| Режимы обхода «по списку» / «весь трафик» (`bypass_scope`) | ✅ |
| Запуск/останов движка, лог, статус, uptime | ✅ |
| TG WS Proxy: headless, ссылка `tg://`, проверка `--check` | ✅ |
| Конфликт порта: определение чужого прокси и запуск вместо него | ✅ |
| Автоподбор с прогрессом, отменой, историей | ✅ |
| Сторож стратегии (watchdog): фоновая проверка + автопереподбор | ✅ |
| Внешние списки доменов (Re-filter + зеркала + свои URL), автообновление | ✅ |
| «Доктор»: диагностика в один клик + экспорт zip для issue | ✅ |
| Трей, закрытие в трей, автозапуск (schtasks HIGHEST) | ✅ |
| CSP в WebView, валидация IPC-команд, атомарная запись настроек | ✅ |
| Установщик NSIS, отдельные папки установки и данных | ✅ |
| CI: fmt/clippy/tests/svelte-check/audit, actions запинены по SHA | ✅ |
| Служба `SYSTEM`, portable-режим | ⏳ следующий этап |
| DNS/hosts, исключения приложений, Xray «прокси для приложений» | ⏳ |
| ByeDPI на Windows | ⏳ (нет движения в MVP) |

## 2. Процессы

```
manka.exe (Tauri, UI + трей)
 ├─ winws2.exe / winws.exe   (WinDivert, права администратора)
 └─ tg-ws-proxy.exe          (127.0.0.1:1443, без трея)
```

`manka.exe` — единственный владелец дочерних процессов. При выходе через трей или закрытии
окна без «в трей» процессы останавливаются. При закрытии в трей движок продолжает работать.
При старте, если `settings.enabled = true`, движок поднимается автоматически.

Windows-версия повторяет профиль Discord voice/STUN из Android: при включённом
`discord_voice` в аргументы winws добавляется UDP-профиль на порты
`19294-19344,50000-50100` с фильтром `discord,stun` и fake-пакетом. Это
стабилизирует голос при UDP-шапинге, но не открывает заблокированный IP
медиасервера трансляции.

## 2.1 Простой и расширенный режим

Верхняя шапка — единая полоса с логотипом, статусом обхода, переключателем
«Простой / Расширенный» и кнопками окна. Нативная рамка Windows отключена
(`decorations: false`), перетаскивание идёт через `data-tauri-drag-region`,
кнопки вызывают `minimize/toggleMaximize/close` Tauri. Закрытие по-прежнему
учитывает `close_to_tray`.

- **Простой режим** — главная без бокового меню в стиле Aurora: hero с orb,
  текущая стратегия и метрики (задержка, сеть, скорость), карточки Zapret и
  WARP, тонкая плашка Telegram (только если найден Telegram Desktop) и нижний
  floating dock «Обзор / Монитор / Проверка» с FAB автоподбора.
- **Темы.** Aurora (тёмная) — по умолчанию, Clay (светлая) — тёплая бумажная
  тема с бирюзовым акцентом. Переключатель есть в шапке и в
  «Настройки → Основное → Оформление»; выбор хранится в `settings.theme` и
  применяется до первой отрисовки, чтобы не было тёмной вспышки.
- **Расширенный режим** — боковое меню: «Главная», «Подбор и стратегии»,
  Telegram, WARP, «Монитор», «Диагностика», «Настройки». Telegram и WARP
  появляются в меню только когда соответствующий клиент установлен. Компоненты
  и журнал больше не занимают отдельные пункты: они открываются в настройках.
- **Подбор и стратегии** — один экран с тремя вкладками:
  - «Автоподбор» — один общий прогон: он измеряет каждый встроенный сервис,
    выбирает общую стратегию и сам показывает, какие сервисы нужно вынести в
    отдельные профили;
  - «Стратегии» — ручной список встроенных, магазинных и сохранённых стратегий;
  - «Сервисы» — два списка, которые заполняются автоматически после общего
    автоподбора. Слева сервисы на общей стратегии (YouTube, Instagram,
    Facebook, TikTok, Cloudflare). Справа — «Отдельные профили»: Discord,
    «Общие сайты» (X/LinkedIn/Rutracker/OpenDesign) и добавленные вручную сайты.
    Для каждого справа видно выбранную стратегию, процент и время подбора.
- **Свой сервис.** В правом списке кнопка «Добавить сервис» просит адрес сайта,
  вытаскивает из страницы ссылки/скрипты/картинки, показывает полученный список
  для правки и сохраняет его как отдельную вкладку. «Подобрать» запускает
  автоподбор только по ссылкам этого сервиса, а «Профиль» в результатах
  добавляет победивший TLS-профиль к текущей общей стратегии, не заменяя её.
  Так один `winws2` одновременно обслуживает общий трафик и отдельные правила
  для Discord/YouTube/своего сайта.
- **Настройки** разложены по вкладкам: «Основное», «Обход», «Приложения»,
  «Сеть», «Компоненты», «Обновления», «Журнал», «Система».
- **Cloudflare WARP** Manka не устанавливает и не тащит в установщик: он
  находит официальный `warp-cli.exe`, показывает версию и состояние,
  подключает/отключает и меняет режим (`warp`, `proxy`, `doh`, `dot`).
  Для `proxy` показывается SOCKS5-порт из настроек клиента.

Клик по иконке в трее открывает отдельное borderless-окно `tray` (360×470): статус,
текущая стратегия, большая кнопка обхода, переключатели Telegram-прокси и WARP
(если клиент установлен), быстрые действия. Это окно
не является нативным меню и не использует галочки; оно позиционируется над курсором
рядом с треем (в пределах рабочей области, без наложения на панель задач) и
скрывается при клике снаружи, повторном клике по иконке или открытии главного окна.

Почему без службы в MVP: служба `SYSTEM` — отдельный этап. Сейчас используется планировщик
Windows с `HIGHEST`: автозапуск при входе проходит без UAC, а ручной запуск требует одного
подтверждения (или «Перезапустить от администратора»).

## 2.2 Проверка медиа, а не только страниц

Раньше проверка считала успехом любой HTTP-ответ: `youtube.com` открывался,
`redirector.googlevideo.com` отвечал 200 — значит «YouTube работает». Реальный
видеопоток идёт с `rr*.googlevideo.com`, и на тестовой сети эти хосты висели на
TLS, хотя страница и превью грузились. Та же ошибка была у Instagram: корень
`scontent.cdninstagram.com` отдавал 404, но засчитывался как успех, а фотографии
в ленте не открывались.

Что изменено:

- автоподбор и сторож один раз на час достают с watch-страницы YouTube реальные
  `rr*.googlevideo.com` и проверяют `https://<host>/generate_204`; ответ должен
  быть строго `204`, иначе стратегия не считается YouTube-стратегией;
- `generate_204` с любым другим статусом теперь ошибка, а не успех;
- в целях Instagram появились реальные WebP-файлы `static.cdninstagram.com`,
  а не только корень сайта;
- PAC для Instagram/WhatsApp слушает стабильные порты `51013–51015` и после
  записи в реестр вызывает `InternetSetOption(REFRESH)`. Иначе Chrome после
  перезапуска Manka продолжал ходить в старый мёртвый порт и молча падал в
  `DIRECT` — страница открывалась, картинки нет;
- через PAC идёт только HTML/API Instagram и WhatsApp. `scontent*.cdninstagram.com`
  и `fbcdn.net` остаются `DIRECT`: подписанный URL принадлежит конкретному
  CDN-узлу, и попытка провести его через общий Meta-edge даёт 404/ERR_FAILED.
  На тестовой сети прямой запрос к `scontent-cph2-1.cdninstagram.com` через
  ALT12 вернул 200, а через PAC — ошибку.

## 2.3 Автоматическое разделение сервисов

Первый автоподбор — не просто «выбрать одну стратегию». `autoselect::run`
считает результат по каждому сервису отдельно:

- глобальный прогон берёт **все** URL каждой выбранной группы, а не quick-
  выборку из двух штук, и не останавливается после N идеальных стратегий:
  общий победитель может не быть победителем для Discord или YouTube;
- для YouTube в проверку входят реальные `rr*.googlevideo.com/generate_204`;
- для Discord выполняется настоящий TLS WebSocket-хендшейк
  `wss://gateway.discord.gg/?v=10&encoding=json` с ожиданием
  `101 Switching Protocols`. HTTP-ответы `discord.com`/`gateway.discord.gg`
  больше не считаются доказательством: приложение живёт на WebSocket;
- `choose_services` выбирает общую стратегию по `control_ok`, числу групп с
  100%, числу групп ≥80% и YouTube-critical. Сервис получает отдельный профиль,
  если другой кандидат лучше его группы на 10+ пунктов или поднимает группу
  ниже 80% до 80%+;
- вкладка «Сервисы» после прогона сразу показывает слева то, что работает на
  общей стратегии, а справа — автоматически вынесенные сервисы с процентом;
- кнопка «Применить разделение» вызывает `auto_apply_composite` и собирает
  один шаблон: общая стратегия + узкие TLS-профили для вынесенных сервисов.

Почему группы не пересекаются: раньше «Общие сайты» содержали Instagram и
Facebook, хотя для них есть отдельные группы. Один и тот же хост попадал в два
профиля, и они могли перехватывать трафик друг друга. Теперь «Общие сайты» —
это только X, LinkedIn, Rutracker, Proton и OpenDesign; Instagram/Facebook/
TikTok измеряются и обслуживаются своими группами. Домены для отдельного
профиля «Общие сайты» дополнительно очищаются от доменов сервисных групп.

Ручной сценарий остаётся только для **своего** сайта: «Добавить сервис» →
разбор страницы → «Подобрать» → «Профиль». `compose_service_strategy` собирает
профиль из текущей общей стратегии и TLS-профиля победителя:

- из базового шаблона удаляются профили, чьи `--hostlist-domains` целиком
  покрыты доменами сервиса;
- общие TCP/TLS/HTTP-профили получают `--hostlist-exclude-domains=<домены>`;
- в конец добавляется `--filter-tcp=443 --filter-l7=tls` с desync-аргументами
  победителя и `--hostlist-domains=<домены>`;
- переменные/опции/флаги базовой стратегии копируются в новый пресет,
  выбранные значения опций переносятся на новый id.

Ограничения: композит только для Zapret 2; берётся первый TLS-профиль
победителя (без UDP/QUIC/voice); список доменов ограничен 100 и проверяется по
`[a-z0-9.-]`. Профиль сохраняется в `presets.json` как пользовательская
стратегия и запоминается в `settings.service_profiles` под id вкладки
(`discord`, `general`, `custom:site-...`). Если активную стратегию сменить на
обычную, записи очищаются: отдельный профиль имеет смысл только пока работает
его композит.

## 3. Компоненты

`crates/manka-core/src/components.rs`:

- **Zapret** ← `https://api.github.com/repos/bol-van/zapret-win-bundle/commits/master` (резолв
  полного SHA), затем скачивание по **иммутабельному URL** `codeload.../zip/<полный SHA>` —
  метка версии (12 символов SHA) всегда соответствует содержимому. Из архива берётся папка
  `zapret-winws/`. Установка в `components/zapret/<sha>`, переключение `current.json`,
  хранение предыдущей версии для отката.
- **TG WS Proxy** ← последний релиз `valnesfjord/tg-ws-proxy-rs`, ассет
  `tg-ws-proxy-x86_64-pc-windows-gnu.zip` (fallback — win7-сборка). Перед распаковкой
  **обязательная проверка SHA256** по полю `digest` из GitHub API; без дайджеста установка
  отменяется. Установка в `components/tgws/<tag>`, откат поддержан.
- **Cloudflare WARP** (`warp.rs`) — не скачивается и не распаковывается Manka.
  Ищется официальный `warp-cli.exe` в `Program Files\Cloudflare\Cloudflare WARP`;
  статус, версия, режим и SOCKS5-порт читаются через `--json status/settings`,
  подключение и отключение — через `warp-cli connect/disconnect`. Все вызовы
  консольные и идут через `hidden_tokio_command`, без окна CMD.
- Наборы CDPI (store.rs) — та же проверка дайджеста для zip-архивов.
- При установке записывается SHA256 главного exe (`current.json: exe_sha256`); «Доктор»
  сверяет его повторно (`verify_installed`) и заметит подмену файлов после установки.
- Повторная установка с той же версией не выполняется (сравнение `current.json`).
- Лимиты: скачивание ≤ 1 ГБ, распаковка ≤ 2 ГБ (zip-бомбы), zip-slip-гвард на путях.

## 3.1 Сторож, супервизор, списки, «Доктор»

- **Сторож** (`watchdog.rs` + фоновый цикл в shell): раз в `watchdog_interval_min` минут
  прогоняет 2 запроса по ≤8 целям (по 2 URL на выбранную группу + до 2 своих) через
  активный движок. Пробы идут через Schannel (native-tls), чтобы TLS-фингерпринт был
  близок к браузерному, а не к rustls. Здоровье = успех ≥80%; при деградации проверяются
  контрольные URL (gstatic/ya.ru): если и они мертвы — виновата сеть, ничего не делает.
  Авто-починка (`watchdog_auto_fix`) срабатывает только после **2 подряд** деградировавших
  проверок и не чаще, чем раз в 2 часа (`AUTOFIX_COOLDOWN_MS`). Найденная стратегия
  применяется, только если она минимум на 20 п.п. лучше текущей (текущая всегда участвует
  в прогоне) и даёт ≥50%. Перед применением сохраняется снапшот (последняя known-good
  стратегия), через 5 минут — контрольная проверка: не прошла → автоматический откат
  (событие `watchdog-rollback`). Здоровая стратегия записывается в `last_known_good`,
  кнопка «Вернуть рабочую стратегию» на главном экране восстанавливает её вручную.
  События: `watchdog` / `watchdog-fixed` / `watchdog-failed` / `watchdog-rollback`.
- **Супервизор процессов** (тот же цикл): если обход включён, но движок мёртв (антивирус,
  краш) — перезапуск с экспоненциальным backoff (1м → 2м → … → 30м); то же для
  TG-прокси. Раньше упавший winws оставался мёртвым до ручного вмешательства.
- **Сироты**: `relaunch_elevated` и установка обновления сначала останавливают дочерние
  процессы; `get_state` возвращает список неуправляемых winws/tg-ws-proxy (включая
  невидимые без прав админа), главный экран показывает баннер с кнопкой «Завершить»
  (`kill_orphans`). «Аварийный стоп» (`emergency_stop`) останавливает всё и добивает
  остатки одной кнопкой.
- **Списки** (`lists.rs`): источники по умолчанию (Re-filter, raw.githubusercontent +
  зеркало jsDelivr) + пользовательские https-URL. Скачанное нормализуется (комментарии,
  `*.`/ `+.` префиксы, мусор отбрасываются), мержится со встроенным списком в
  `lists/effective-hostlist.txt` — именно он подставляется в `--hostlist=`. Режим
  `bypass_scope=all` отключает инъекцию hostlist (десинк на весь TLS/HTTP). В режиме
  «по списку» пустой hostlist — это ошибка запуска с явным сообщением, а не молчаливый
  десинк всего трафика. CF-домены Telegram-прокси (`refresh_tgws_domains`) заменяются
  из upstream целиком — умершие upstream домены не копятся локально.
- **«Доктор»** (`doctor.rs`): права, установка движка, целостность бинарников, чужие
  DPI-процессы (GoodbyeDPI/ByeDPI/чужие winws), антивирус (Kaspersky) с подсказкой
  исключений, драйвер WinDivert, владелец
  порта прокси, папка данных в облачной синхронизации, консистентность автозапуска, списки.
  `export` собирает zip (doctor.txt + логи ≤512 КБ + settings.json с вырезанным секретом +
  current.json компонентов) в `results/manka-diagnostics-<дата>.zip`.

## 4. Стратегии

Нормализованная модель (`Strategy`): `engine`, `template`, `kit_id`, `variables`, `options`,
`flags`, `tcp_ports`, `udp_ports`, `source`, `tags`.

Рендер (`crates/manka-core/src/args.rs`):

1. `$LOCALCONDITION(flag==true ? a : b)` по значениям `jparams` набора;
2. подстановка `%NAME%` (переменные набора + выбранные значения опций, до 5 проходов);
3. `$GETCURRENTDIR()`/`%~dp0` → папка набора, `$KIT`, `$ENGINE`, `$LUA`, `$FAKE`,
   `$LISTS`, `$EXCLUDE`, `{sni}`;
4. разбиение командной строки с учётом кавычек (обратные слэши путей не трогаются);
5. для `winws2` `--wf-tcp/--wf-udp` переводятся в `--wf-tcp-out/--wf-udp-out`
   (winws2 не принимает legacy-форму), при отсутствии WinDivert-фильтра добавляется `--wf-tcp-out=80,443`;
6. для `winws2` при отсутствии `--lua-init` подключаются `lua/zapret-lib.lua` и `lua/zapret-antidpi.lua`;
7. удаляются Android-only опции (`--ssid-filter`, `--nlm-filter`) и пустые профили `--new`.

Встроенные стратегии: 12 штук (7 для zapret2, 5 для legacy) + **6 прямых
портов Flowseal** (`General`, `ALT10`, `ALT11`, `ALT12`, `ALT14`, `Simple
Fake`) + каталог быстрых (20–25) и полных кандидатов. Порты Flowseal повторяют
multi-profile схему: HTTP, TLS, QUIC, голос Discord, медиа Discord на портах
2053/2083/2087/2096/8443 и отдельный YouTube-профиль. Точные Flowseal-блобы
(`tls_google`, `stun2`, `tls_4pda`) не входят в bol-van-бандл, поэтому
используются встроенные `fake_default_tls`/`fake_default_quic`; все шесть
шаблонов проверены `winws2 --dry-run`. Исходники Flowseal — MIT, атрибуция в
`crates/manka-core/src/flowseal.rs`.

### 4.1 Игровой фильтр и IPSet

`args.rs` добавляет overlay-профили после hostlist-инъекции:

- **Game filter** (`game_filter_mode = off|tcp|udp|all`): расширяет
  `--wf-tcp-out/--wf-udp-out` на `game_filter_tcp/udp` (по умолчанию
  `1024-65535`) и добавляет отдельный TCP/UDP-профиль. Выключен по умолчанию:
  широкий UDP-захват может мешать играм без блокировок.
- **IPSet** (`ipset_enabled`): если `lists/ipset-all.txt` непустой, добавляются
  отдельные профили `IP TLS` и `IP QUIC` с `--ipset=...`. Список можно ввести
  вручную или собрать через DNS (`ipset::build_for("discord"|"youtube"|"all")`);
  сторонние ipset-базы не скачиваются. Файл содержит только адреса/CIDR;
  комментарии сохраняются в UI, но не пишутся в файл для winws.

### 4.2 Монитор и приложения

- `monitor.rs` суммирует `InOctets/OutOctets` физических интерфейсов
  (Ethernet/Wi-Fi/PPP/WWAN; WARP/TUN исключены, чтобы не удваивать байты) и
  считает delta по `GetProcessIoCounters`. Первый снимок даёт нулевые скорости,
  последующие — за секунду. I/O процесса включает диск, поэтому UI называет это
  активностью, а не точным сетевым трафиком.
- `background.rs` раз в 2 секунды проверяет `app_rules`: если выбранный процесс
  запущен, обход включается; когда последний процесс закрылся, возвращается
  прежнее состояние. Это автоматизация, а не per-process фильтрация: штатный
  `winws` не умеет выбирать пакеты по PID. Для настоящего per-app нужен
  WinDivert-брокер или модифицированный движок.

## 5. Магазин CDPI

`refresh_index` скачивает `codeload.github.com/Storik4pro/CDPIUI-Store/zip/refs/heads/main`
и сохраняет JSON/MD. `items()` разбирает категории (`configs`, `subscriptions`, ...).
Установка набора:

- релиз репозитория из `version_control_link` (или прямая ссылка для `lsubscription`);
- архив распаковывается в `kits/<store_id>`, пишется `manka-kit.json` с версией;
- JSON-пресеты (`meta` = `IC:`/`UC:`) переводятся в `Strategy`; target
  `CSZTBN012` → winws, `CSZTBN062` → winws2, `CSBIHA024` → ByeDPI (пропускается);
- локализация `$LOADSTRING(...)`, `commaVars`, `availableCommaVarsValues`, `jparams`.

Проверено на реальных наборах: YtDisBystro 3.4, zapret-discord-youtube 1.10.3,
zapret-discord-youtube-alt 1.9.1 — установка и рендер аргументов.

## 6. Автоподбор

`crates/manka-core/src/autoselect.rs`:

1. кандидаты: активная, встроенные, установленные CDPI и сохранённые
   пользовательские/авто-стратегии; дедупликация по `engine::template`;
2. если готовые пресеты дают меньше 80% или ломают критичные ресурсы YouTube,
   включается второй этап с сгенерированными вариантами; полный перебор — только
   по явной настройке;
3. основной движок останавливается, снимается baseline без обхода;
4. каждый кандидат: рендер → запуск winws → ожидание 0.8–1.6 с → пробы → остановка;
5. пробы: TLS + HTTP + первые 64 КБ, ошибки обрезки/таймаута; 8 параллельных целей,
   несколько запросов на цель;
6. балл: процент успеха, затем средняя задержка; при 100% N раз подряд движок пропускается;
7. прогресс идёт событиями `auto-progress`, отмена — `auto_cancel`;
8. во время прогона пресеты не создаются. Победитель сохраняется/переиспользуется
   только при явном применении (`save_auto`), история — `results/history.json`;
9. при старте чистятся только копии встроенных/CDPI-пресетов и дубликаты;
   уникальные авто-стратегии остаются кандидатами для других сетей.

## 7. Данные и файлы

См. `docs/DATA.md`. Все записи — атомарные (`MoveFileExW` с `REPLACE_EXISTING|WRITE_THROUGH`),
JSON в UTF-8; повреждённый `settings.json` бэкапится как `settings.corrupt-*.json`, а не
затирается молча. Данные лежат рядом с программой, в `<папка установки>\data` (одна папка на
всё); данные старого `%LOCALAPPDATA%\MankaData` переезжают туда при первом запуске.

## 8. Следующие шаги

Реализовано к 0.10.1: служба `SYSTEM` с named pipe IPC (0.8.0), WARP split
tunnel (0.9.0), DNS/DoH и режимы IPv6 (0.10.0), локальный DNS-резолвер и GUI
без UAC (0.10.1), подписанные манифесты, импорт zapretgui, ByeDPI/SOCKS и
кодогенерация TS-типов (разделы 25–27).

Осталось на будущее:
1. **Разделение трафика по приложениям** (per-app split) — требует форка winws2
   (см. подход mqclass/zapret2-gui) либо WinDivert-фильтров по процессам.
2. **Per-app sing-box/TUN** — WARP split покрывает домены и голос Discord через
   официальный клиент; для приложений по PID нужен отдельный TUN-слой.
3. **Сервисный брокер репозитория стратегий и системного DNS** — сейчас
   `presets.json`, списки и смена системного DNS остаются admin-only; установка
   компонентов, откат и импорт zapretgui уже работают через службу без UAC.

## 9. Сеть и профили стратегий

Одна и та же стратегия не работает у разных провайдеров. Поэтому `settings.json`
хранит `network_key` (адаптер|шлюз|MAC) и `network_profiles` - по одной
проверенной стратегии на сеть.

- при старте и раз в 5 минут фоновая задача определяет сеть;
- при смене сети применяется профиль этой сети, сбрасывается серия неудач
  сторожа и разрешается немедленный автоподбор после первой деградации;
- после успешной проверки сторож записывает активную стратегию в профиль сети;
- если сеть определить нельзя (`unknown`/`offline`), профиль не применяется.

Сторож проверяет YouTube целиком: главную, превью и `youtubei.googleapis.com`.
Стратегия, у которой API не отвечает, считается нездоровой даже при 100%
остальных целей. Автоподбор ранжирует так: сначала контрольные сайты, затем
критичные ресурсы YouTube, затем общий процент.

## 10. Проверка «обход сломал интернет»

Если цели и контрольные сайты не отвечают, сторож останавливает движок на
1.5 секунды и проверяет контрольные сайты без обхода. Если без движка они
работают - виноват обход: автоподбор запускается немедленно. Если не работают -
пропала сеть, стратегия не меняется.
## 11. Один движок и автозапуск

`bring_engine_up` перед стартом убивает осиротевшие `winws`/`winws2` из папки
компонентов: два экземпляра одновременно цепляют WinDivert и ломают сеть.
`start_proxy_impl` так же убирает осиротевшие `tg-ws-proxy`, иначе старый
процесс держит порт 1442.

Задача автозапуска создаётся через `Register-ScheduledTask` с
`RunLevel Highest`, `AllowStartIfOnBatteries`, `DontStopIfGoingOnBatteries`,
`DontStopOnIdleEnd` и без лимита времени. При каждом старте она пересоздаётся,
чтобы старые версии с настройками «только от сети» и «останавливать при
окончании простоя» не оставались на машине. Если приложение запущено без прав
администратора и обход включён, оно перезапускает себя через UAC.
## 12. Telegram: прямой DC, Cloudflare как запас

Прокси получает `--dc-ip` для DC1–DC5 всегда, даже когда включён
`--default-domains`. Иначе `tg-ws-proxy-rs` вообще не пробует прямой WebSocket
к Telegram и уходит на медленный Cloudflare-fronting (единицы КБ/с, сообщения
«еле-еле»). Прямой маршрут использует SNI `kwsN.web.telegram.org`, поэтому
домены Telegram должны оставаться в hostlist обхода. Если прямой IP заблокирован,
прокси после `--ip-fail-cooldown` переключается на Cloudflare.

Медиа идёт по WebSocket (`--no-h2`), потому что HTTP/2 `/api` через CF рвётся
под десинком.

## 13. Медиа WhatsApp/Instagram и блокировка Meta по IP

У некоторых провайдеров адреса Meta (`www.instagram.com`, `*.whatsapp.net`,
`graph.facebook.com` и т.д.) уходят в чёрную дыру: TCP открывается, TLS висит.
DPI-обход здесь не помогает — блокировка на уровне IP.

Manka поднимает локальный PAC + CONNECT-прокси (`src-tauri/src/whatsapp_media.rs`):

- PAC публикуется на стабильных портах 51013-51015, прописывается в
  `HKCU\...\Internet Settings\AutoConfigURL` **и включает `ProxyEnable=1`** —
  без этого WinINET/Chrome игнорируют PAC (так «прокси есть, а Instagram не
  грузится» на работе);
- `*.whatsapp.com`, `*.whatsapp.net`, `*.instagram.com` идут через прокси,
  `*.cdninstagram.com`/`*.fbcdn.net` и `*.fna.whatsapp.net` — DIRECT (подписные
  CDN-URL живут на конкретном узле);
- край выбирается реальным TLS+HTTP тестом (отдельно роль WhatsApp: HTML +
  WS-апгрейд + static CDN; отдельно роль Instagram) и пере-теструется каждые
  120 с: Meta блокирует IP динамически;
- если ни один край не проверен, прокси стоит в standby и реестр не трогает;
  при появлении края включается сам, при исчезновении — отключается;
- стратегические пробы (`probe.rs`) ходят через тот же край (установка
  `probe::set_meta_proxy`), иначе автоподбор мерил Instagram DIRECT, видел 0%
  у всех кандидатов и не создавал профиль сервиса;
- чужой PAC или статический корпоративный прокси не перезаписываются; PAC
  снимается при выходе и при полном удалении (вместе с `ProxyEnable`, если
  `ProxyServer` пуст).

`hosts` не используется: Kaspersky Endpoint Security блокирует запись в него
даже процессам с правами администратора. Если в Chrome включён сторонний
VPN/прокси (Browsec, Touch VPN и т.п.), он перехватывает трафик раньше
системного PAC — Doctor такие расширения показывает.

## 14. Первый запуск: мастер

Шаги: приветствие → скан окружения (конфликты, антивирус) → компоненты →
**«Списки и стратегии»** → автоподбор.

На шаге 3 команда `setup_fetch_all` скачивает всё одним нажатием: доменные
списки (`lists::update`) и целиком каталог CDPI (`store::install_all`): наборы
стратегий `configlist` + списки-подписки `lsubscription). Отдельные сбои
подписываются в UI по каждому набору, мастер не блокируется. Старый
Zapret-Discord-Youtube v1 (`CSZEFL002`) из каталога убран: Flowseal 2.0.0
переехал на ядро zapret2, его набор — `CSZEFL004`. Установленный, но никем не
используемый старый kit удаляется при старте (`store::prune_removed`).

Шаг 4 применяет результат автоподбора так же, как вкладка «Автоподбор»:
композиция с сервисными разделениями при наличии dedicated-профилей, иначе —
просто лучший кандидат с учётом `control_ok`/`critical_ok`.

## 15. Discord voice, split coverage and the list-scope trap (0.7.3)

Three separate defects made services look "broken again every day":

1. **Voice profile did not match the new Discord backend.** Manka appended
   `--filter-l7=discord,stun --payload=discord_ip_discovery,stun --lua-desync=fake...`.
   The 2026 backend (Cloudflare, `c-arnNN.discord.media:8443`, media on `:19341`)
   authenticated with DTLS; `pktmon` showed 3136 outgoing packets and **zero fake**
   packets, so the voice flow went through unprotected and the provider blackholed it
   after the first ping. Text (TLS/443) kept working, which is why re-picking a TLS
   strategy never helped. The profile is now port-based, its payload set is
   `discord_ip_discovery,stun,dtls_client_hello`, and the decoy is Flowseal's
   `ACTIVE_DISCORD_UDP.bin` (`assets/discord-voice.bin`, MIT): 16 zero bytes were
   ignored by the DPI and the DTLS/RTP flow was still blocked. Live call after the
   change: pings every 5 s (RTT 31-42 ms), inbound audio 1704 -> 2352 packets.
2. **Split excluded HTTP.** `compose_base` inserted `--hostlist-exclude-domains` into
   every HTTP/TLS profile of the main strategy, but only a TLS/443 profile was added
   for the service. HTTP/80 for those domains was processed by nobody.
   `insert_exclusion` now runs on TLS profiles only.
3. **`bypass_scope = list` + incomplete hostlist.** With list scope only hosts present
   in `effective-hostlist.txt` are processed at all. The built-in list lacked
   `instagr.am`, `ig.me`, `igsonar.com`, `igcdn.com`, `facebook.net`, `fbsbx.com`,
   `threads.net`, `threads.com`, TikTok CDNs (`byteoversea.net`, `ibytedtos.com`,
   `ibyteimg.com`, `ipstatp.com`) and even the probe targets
   `www.cloudflare.com` / `cdnjs.cloudflare.com` / `speed.cloudflare.com`.
   The probe targets matter for autoselect: a host outside the list is never bypassed,
   so its score is unrelated to the strategy. `challenges.cloudflare.com` stays in
   the exclude list, hence the exact `www.cloudflare.com` entry.

Practical consequence: when an app stops while autoselect still reports 100 %, check
**what protocol** it uses (voice/DTLS, QUIC, another port) and whether the host is
covered at all. A new strategy cannot fix a profile that does not match the flow.

## 16. Voice-aware autoselect and the 2053-8443 control socket (0.7.4)

The 0.7.3 voice profile fixed the UDP media flow, but Discord opens a **TCP/TLS
WebSocket to `*.discord.media` on a random port** before it starts media: 443, 2053,
2083, 2087, 2096 or 8443. Flowseal #18993 documented the same provider behaviour:
443 connected, 2053-8443 hung in `CONNECTING`, so calls worked only when Discord
happened to assign an edge listening on 443. The kit's own "media" profile is not the
pipeline autoselect measured on 443, so keeping it was a gamble.

Two rules now apply:

1. `compose::service_profiles` takes the **generic 443 TLS pipeline of the winning
   strategy** (the one without its own hostlist, i.e. the one the probes scored) and
   rewrites its `--filter-tcp=` to the union of all TLS ports that strategy uses
   (`443,2053,2083,2087,2096,8443`). For a Discord domain set the known media ports are
   added even when the winner is a plain 443-only candidate, because Discord picks the
   RTC port at random. `append_service_profiles` adds those ports to `--wf-tcp-out`;
   when a template has no WinDivert filter at all, it synthesizes one from the profile
   ports instead of letting render fall back to `80,443` and lose 8443. The kit's
   separate media pipeline is dropped by `compose_base` when the service domains cover
   it.
2. Autoselect probes both halves of voice through the candidate's own engine:
   - `voice://<ip>:<port>` - the 8-byte Discord ping to the last media server
     (`RTC connected to media server:` line, case-insensitive; the old parser looked
     for uppercase `Connected` and silently skipped the check);
   - `voice-rtc://<host>:<port>` - a real Schannel TLS handshake to the last
     `[RTCControlSocket] [CONNECT] wss://…` host.
   Both results are added to the `discord` group score and to the baseline. A dead
   RTC socket therefore lowers the Discord percentage even when `discord.com` and
   YouTube are green, and `choose_services` can pick a dedicated voice-capable
   strategy. The UDP ping is cached by the candidate's voice arguments, because most
   built-ins share one appended profile.

Diagnostics added for the "all strategies red" class of reports (Flowseal #19647,
GoodbyeDPI #853): Doctor checks whether IPv6 TCP to YouTube fails while IPv4 works
(only when a `::/0` route exists, so intentionally disabled IPv6 is not flagged) and
whether DNS answers with `0.0.0.0`/loopback (a sinkhole no DPI strategy can fix),
warns about `bypass_scope = all` (breaks SSH/RDP/banking, ByeDPI #424), and
autoselect reports whether nothing worked even without bypass, whether every
strategy made it worse, or whether the voice server is IP-blocked (baseline voice
also dead). Voice is only probed when the Discord client log is younger than 24
hours; otherwise the score stays TLS-only. The Doctor report runs on a blocking
thread so the window stays responsive.

Live verification on 2026-12-11: the active composite was widened to
`443,2053,2083,2087,2096,8443` (template and `--wf-tcp-out`). Before the change the
RTC socket logged `HEARTBEAT ACK TIMEOUT` every ~2m20s; after the restart the next
reconnect used the widened profile and ACKs were continuous for 5+ minutes. Two media
servers (`104.29.136.184:19341`, `35.217.15.68:50019`) answered pings with 22-27 ms
RTT, with inbound audio and 1280x720 screen share running. This confirms the failure
was the un-desynced TCP control socket, not the UDP voice profile alone.

## 17. PAC hysteresis, composite watchdog and native autostart (0.7.6)

- **Meta PAC flapping.** The live log showed
  `whatsapp/instagram proxy disabled: every Meta edge became unreachable` followed by
  `enabled: Meta edge became reachable` every ~2 minutes. The maintenance loop now:
  wakes immediately on a failed CONNECT (debounced to 10 s), tries the alternate
  verified edge after a 3 s connect timeout, and only removes our PAC after two
  consecutive empty probes. It compares the exact PAC URL before clearing, so another
  app's local `127.0.0.1/proxy.pac` is not touched. A crash that leaves our dead PAC
  is cleaned on the next start.
- **Watchdog and service splits.** When autoselect recommends dedicated service
  profiles, the watchdog now applies a composite (common winner + splits) instead of
  flattening to one rule. The comparison score is the average of the common strategy
  and the services actually getting a dedicated profile. Recheck timestamps are
  computed after the long autoselect run (so the 5-minute verification is real), and
  a first degraded reading is confirmed after 45 seconds instead of waiting for the
  next 15-minute interval. `kit_id` is preserved when a composite is built from a
  store base.
- **Autostart without PowerShell.** The task is written as UTF-16LE XML and registered
  with `schtasks /Create /XML` (`InteractiveToken`, `HighestAvailable`, battery and
  idle stops disabled, `PT0S`). `schtasks /Query /XML` is decoded from UTF-16 before
  comparing, so an up-to-date task is not recreated on every start. UAC relaunch uses
  `ShellExecuteW("runas")` with `--relaunch-wait`; no hidden PowerShell process is
  spawned.
- **Store/legacy rendering.** `compose_base` expands `%VAR%` and
  `$LOCALCONDITION(...)` before splitting profiles and carries referenced `--blob=`
  definitions into the global command line. Legacy `winws.exe` voice rules no longer
  receive `--payload=...` (the option does not exist in winws and made the whole
  strategy fail).
- **Probes.** Discord gateway/RTC connections are IPv4-first with a hard per-address
  and overall timeout; HTTP 5xx is a failed probe. The HTTP client and frequent
  regexes are cached; GitHub pages fall back to the REST API if the HTML layout
  changes.
- **Engine lock.** Start/stop transitions share a `tokio::Mutex`, so UI commands,
  the supervisor, app rules and list refreshes cannot kill a freshly started engine.

## 18. Meta PAC toggle, network events and DoH diagnostics (0.7.7)

- **PAC toggle.** `Settings::meta_pac_enabled` (default true) gates only the system
  PAC publication, not the local proxy server. `whatsapp_media::set_enabled`
  removes our exact `AutoConfigURL` when disabled and wakes the maintenance loop
  when enabled. The server can stay in standby; removing a foreign local PAC is
  never attempted.
- **Network watcher.** `network_watch.rs` arms `NotifyAddrChange` and signals
  `CoreState::network_changed`. The background loop selects on that notification
  instead of always sleeping 60 s, so a Wi-Fi/address change applies the saved
  network profile and re-probes Meta edges immediately. A sleep gap over 90 s is
  treated as resume and does the same; `WM_POWERBROADCAST` is still future work.
- **DoH diagnostics.** Doctor runs `netsh dns show encryption` and reports the
  number of configured DoH templates. Windows has no single global "DoH on" flag,
  so this is deliberately informational; zero templates is a warning.
- **Telegram CF source.** `lists.rs` uses the same
  `Flowseal/tg-ws-proxy/.github/cfproxy-domains.txt` as the Rust fork's
  `src/default_domains.rs`; the comment there is the guard against future drift.

## 19. MankaHubd service (0.8.0)

The engine and the Telegram proxy can now belong to a `LocalSystem` service instead
of the user's GUI process. The GUI keeps working the old way on portable copies and
older installs; the service is installed by the NSIS installer and starts at boot.

- **One executable, two modes.** `manka.exe --hubd` branches in `main()` before Tauri
  initialises, so the service never creates a WebView2 window or the single-instance
  mutex. `StartServiceCtrlDispatcherW` reports `SERVICE_WIN32_OWN_PROCESS`; stop and
  shutdown controls set a flag, the accept loop notices it within a second and the
  child processes are terminated before the service reports `STOPPED`.
- **IPC.** `\\.\pipe\manka-hubd`, one newline-delimited JSON request per connection:
  `ping`, `status`, `start_engine`, `stop_engine`, `start_proxy`, `stop_proxy`,
  `stop_all`. The pipe DACL is `SYSTEM + Administrators + INTERACTIVE` (no `AN`
  network logon), so the pipe is not reachable over SMB. The server recreates the
  next pipe instance before handling the current client, so status polling never
  waits behind a slow start.
- **Settings ownership.** The GUI remains the only writer of `settings.json`. The
  service reloads the file before every mutating command and never saves it.
  `stop_engine`/`stop_proxy`/`stop_all` set in-memory hold flags; the service
  supervisor honours them so a user stop is not undone. Start commands clear the
  flag. The direct-launch GUI keeps the old semantics.
- **Supervision.** After a 3 s boot delay the service starts the engine/proxy from
  saved settings. Every 20 s it checks the real child handles and restarts a dead
  child with 60 s → 1800 s backoff. This is what keeps the bypass alive when the
  GUI is closed; the GUI supervisor still runs while the GUI is open and both check
  the same child, so no second winws is spawned.
- **Fallback and status.** `hub_client` asks the SCM whether the service exists and
  compares the service `ImagePath` with the current executable, so a portable copy or
  a second install falls back instead of commanding the wrong `data` directory. If
  the service is installed but stopped, an elevated GUI starts it; a non-elevated
  GUI reports the service state instead of starting a second engine. Status reads
  come from the service whenever it answers, so tray/UI see the real PIDs and
  `detect_orphans` does not treat the service-owned engine as an orphan.
- **Installer.** `src-tauri/nsis/hooks.nsh` creates `data/hubd.update`, stops and
  deletes the old service in `PREINSTALL` (the binary is locked otherwise), creates
  it with `start= auto` and SCM recovery in `POSTINSTALL`, and removes it in
  `PREUNINSTALL`. While the marker exists a service start exits immediately, so a
  GUI that reconnects during the upgrade cannot re-lock `manka.exe`; the marker
  expires after 15 minutes. All SCM calls go through `nsExec` (no console window).
- **Not in this stage.** The PAC and WhatsApp/Instagram probe remain in the GUI:
  WinINET/Chrome settings are per-user. Per-app sing-box and split hostlists are
  separate releases.

## 20. WARP split tunnel (0.9.0)

WARP used to be all-or-nothing: connecting it routed the whole machine through
Cloudflare. The WARP screen now manages the client's **include** list, so only the
selected sites and apps use the tunnel while everything else stays direct and keeps
Zapret's desync.

- **Include mode is a one-time manual choice.** `warp-cli` exposes
  `tunnel host add/remove` and `tunnel ip add/remove` but no command to switch
  `split_tunnel_mode`. In exclude mode adding an entry would route it *around* WARP,
  so `warp_split::sync` refuses to run and the UI shows the exact steps (Cloudflare
  WARP → Settings → Split Tunnel) plus a button that launches the official app.
- **Service presets.** `x` adds the X/Twitter roots and CDN names; `discord_voice`
  adds `discord.media` and the exact `c-arnNN.discord.media` RTC host from the client
  log. Discord's UDP media server is an IP, not a domain, so it goes into the IP
  list: `probe::discord_voice_endpoint` supplies it and the background loop keeps
  the last few calls' addresses.
- **Ownership.** Only entries Manka added are stored in
  `warp_split_managed_hosts/ips` and may be removed. A host the user already had is
  never recorded as managed, so disabling the feature cannot delete manual rules.
  Disabling, uninstall, and detecting a switch back to exclude mode all remove the
  managed entries.
- **Background repair.** The 60 s loop in `background.rs` re-reads the WARP settings,
  updates the voice IP when Discord logs a new media server, re-adds entries the
  client dropped, and disables the feature when the mode is no longer include. Every
  `warp-cli` call goes through `hidden_tokio_command` (no console windows).
- **Scope.** This is WARP's own TUN, not a WinDivert per-process redirector and not
  sing-box. It covers destination-based routing (hostnames and IPs), including
  Discord voice UDP. Apps that cannot be identified by destination still need the
  future TUN/proxy-source stage.

## 21. DNS-over-HTTPS and IPv4 preference (0.10.0)

- **No custom resolver.** Windows 11 encrypts DNS itself when a DoH template is
  registered for a resolver and the adapter points at it. `manka-core/src/dns.rs`
  sets the default-route adapter's IPv4/IPv6 servers with hidden `netsh` calls,
  registers templates with `netsh dns add/set encryption … autoupgrade=yes`, and
  flushes the DNS cache. No console windows and no resident proxy.
- **Registry reading.** The current resolver comes from
  `HKLM\SYSTEM\CurrentControlSet\Services\Tcpip(6)\Parameters\Interfaces\{GUID}`
  (`NameServer` / `DhcpNameServer`), with the GUID taken from the default-route
  `MIB_IF_ROW2`. This is language-independent, unlike parsing `netsh` output.
  `DnsBackup` records the adapter, GUID and static lists per family; an empty list
  means DHCP. Restoring uses `source=dhcp` for empty lists and the saved servers
  otherwise. Applying on a different adapter first restores the old one.
- **DoH templates view.** `netsh dns show encryption` is parsed by pairing an IP
  token with the next `https://` line, so the UI works on any Windows display
  language.
- **IPv6 / AAAA.** The DNS screen offers `default`, `prefer_ipv4` (`0x20`) and
  `disable_ipv6` (`0xFF`) via `DisabledComponents` under `Tcpip6\Parameters`.
  The previous value is saved in `ipv6_backup` and restored on "Default" and on
  uninstall. `0x20` keeps IPv6 enabled but tries IPv4 first; `0xFF` disables the
  IPv6 stack so AAAA records stop being used. Both require a reboot and are
  global — Manka does not run a DNS proxy that filters AAAA records per domain.
- **Cleanup.** `full_uninstall` restores DNS and `DisabledComponents` before
  deleting settings; DoH templates are global per resolver and are left in place
  (harmless, and possibly configured by the user already).
- **Split hostlists.** Already covered by composite profiles: each service gets
  `--hostlist-domains=<service set>` and the base TLS profiles exclude those
  domains via `--hostlist-exclude-domains`. The common `effective-hostlist.txt`
  remains only for the base profile; no 0.10.0 change was needed.

## 22. Local DNS resolver in MankaHubd (0.10.1)

The DNS screen can switch from "set a public resolver" to **Manka local DNS**:
the service listens on `127.0.0.1:53` and `[::1]:53` (UDP and TCP), performs
DNS-over-HTTPS itself, serves user hosts overrides and optionally refuses AAAA.

- **Why in the service.** A resident resolver must outlive the GUI and must not
  create a console window. `manka-core/src/dns_server.rs` runs as a task inside
  `MankaHubd`; `Hub::sync_dns_resolver` starts, restarts or stops it from the
  current `dns_local_*` settings. `dns_ensure_local` over the pipe waits for the
  bind before the GUI changes the adapter to `127.0.0.1`, so a failed bind never
  leaves the machine without DNS. `dns_reload` stops it after the adapter has
  been restored.
- **DoH in userspace.** Queries are POSTed to the configured DoH template with
  `application/dns-message` (reqwest, `no_proxy`, 5 s timeout). If DoH fails, the
  resolver falls back to the UDP upstream; that is also the Windows 10 path,
  where native DoH templates are unavailable. AAAA queries are answered with
  `NOERROR/0 answers` before any upstream call when blocking is enabled.
- **Hosts.** `data/hosts.txt` (`IP domain [alias...]`, `#` comments) is validated
  on save and reloaded every two seconds by the resolver, so no service restart
  is needed. It applies only in local-resolver mode; the Windows hosts file is
  never edited.
- **Windows UDP reset.** A UDP socket on Windows can return
  `WSAECONNRESET`/`ConnectionReset` after an ICMP port-unreachable from a client
  that closed early. Treating that as fatal silently killed the IPv4 listener;
  the loop now ignores it and keeps serving.
- **Tests.** Pure tests cover hosts parsing, DNS wire question/reply building,
  AAAA blocking and empty host families. An ignored live test binds
  `127.0.0.1:15353`, sends real UDP queries and checks hosts + AAAA; the live
  system test switched the adapter to 127.0.0.1, resolved a hosts entry and
  `example.com` through DoH, saw empty AAAA, then restored `77.88.8.8/7`.

## 23. WM_POWERBROADCAST (0.10.1)

A hidden top-level window in `network_watch.rs` handles
`WM_POWERBROADCAST`/`PBT_APMRESUMEAUTOMATIC`/`PBT_APMRESUMESUSPEND` and signals
`CoreState::network_changed`, alongside `NotifyAddrChange`. The existing 90 s
sleep-gap detector remains as a fallback for missed broadcasts.

## 24. Unprivileged GUI and data split (0.10.1)

- **Data.** `settings.json`, `hosts.txt`, `logs/` and `results/` moved to the
  user-writable part of `data\` (`data\user`, `data\logs`, `data\results`); the
  NSIS hook grants `Users:(OI)(CI)M` there. `components/`, `kits/`, `lists/`,
  `zapretgui/` and `presets.json` stay admin-only because the SYSTEM service
  executes binaries and strategy arguments from them. `Paths::detect` copies a
  legacy root `settings.json`/`hosts.txt` into `user/` on first launch.
- **Startup.** If MankaHubd is active and `data\user` is writable, the GUI does
  not force a UAC relaunch; the engine/proxy are started through the service.
  Without the service, an enabled bypass still relaunches elevated. The
  first-run wizard also relaunches because it installs admin-only components.
- **Validation.** `Settings::validate_for_service` rejects a fake SNI containing
  whitespace/extra arguments, non-hex `tgws_secret`, `tgws_extra` that tries to
  override `--host`/`--port`/`--secret`, an invalid `byedpi_port`, and malformed
  DoH/upstream values. This is the trust boundary for the now user-writable
  settings file.
- **Service-side component manager (M1).** `install_component`,
  `rollback_component` and `zapretgui_import` first try the `MankaHubd` pipe.
  The unprivileged GUI only sends the fixed component id and a force flag; the
  LocalSystem service resolves the signed manifest, downloads, verifies SHA256,
  unpacks atomically, keeps the previous version and restarts the managed engine
  or proxy if it was running. Without the service the old UAC fallback remains.
- **Admin-only operations.** Store kit installs/removals, list updates, system
  DNS changes, autostart, app updates and full uninstall return an actionable
  "run as administrator" error instead of a raw access-denied. The UI shows the
  service badge and keeps bypass power controls enabled when `service_active`.
- **Still limited in this step:** custom/auto strategies and autoselect saving
  write `presets.json` and therefore need admin; list editing and DNS changes
  need admin. A service-side repository/DNS broker is future work.

## 25. Signed component manifests (0.10.1)

- `crates/manka-core/src/manifest.rs` defines `component.json`: provider
  (`zip_bundle` / `github_release_asset` / `local`), versioning, install
  target/preserve rules, run/health/update metadata and an Ed25519 signature.
- `assets/components/zapret.component.json`, `tgws.component.json` and
  `byedpi.component.json` are embedded in the binary and verified on every load
  against the embedded public key (`MANIFEST_PUBLIC_KEY_HEX`, key id
  `manka-2026`). The canonical signing payload is the manifest JSON without the
  `signature` field in struct order; any edit to a URL, repo, asset pattern or
  target breaks verification.
- The private seed stays outside the repository
  (`%USERPROFILE%\.manka\manifest-signing.key`, or `MANKA_MANIFEST_KEY` in CI)
  and is used by `cargo run -p manka-core --example sign_manifest -- <file>`.
  Installed components get a verified `components/<id>/component.json` copy.
- Component providers read repos/branches/asset patterns from the manifest, and
  ByeDPI (`hufrea/byedpi`) uses the same release-asset path with mandatory
  GitHub SHA256 verification and rollback.

## 26. TypeScript bindings codegen (0.10.1)

- Serialized Rust structs derive `ts_rs::TS` and export into
  `app/src/lib/generated/`; `app/src/lib/types.ts` only re-exports the generated
  index plus the client-only `AutoScope`.
- `node scripts/gen_types.mjs` runs the `export_bindings` tests for
  `manka-core` and the Tauri crate, normalizes sibling imports, writes
  `generated/index.ts`, and `--check` verifies the tree is current. CI runs the
  check in the Rust job. `i64`/`u64` fields are annotated as TS `number` (the
  JSON payload is numeric), and renamed DTOs (`AppData`, `DnsStatus`, `LogInfo`,
  `TargetGroup`, `KitInfo`, `OrphanProcess`, `PortOwner`) keep the public API
  names stable.

## 27. zapretgui import and ByeDPI/SOCKS (0.10.1)

- **zapretgui importer** (`crates/manka-core/src/zapretgui.rs`): downloads
  `zapret-discordyoutube/zapretgui` at a pinned commit, parses `# Preset:` /
  `# Description:` headers and option lines, and checks every reference to
  `bin/`, `lists/`, `lua/`, `windivert.filter/`. Assets come from the installed
  Zapret bundle, Manka lists and public companion mirrors; missing old names are
  resolved through recorded fallbacks (IP sets → `ipset-all`, hostlists →
  `list-general`, renamed blobs), and the two private zapretgui helper Lua files
  (never referenced by any built-in profile) are skipped. References are
  rewritten to `$KIT/...`, assets live under `data/zapretgui/assets`, and
  strategies are stored in `data/zapretgui/strategies.json` with
  `source: "zapretgui"`. Live import of commit `3d4778f...` yields 311 presets
  (171 winws1 + 140 winws2, 0 skipped); the import command also runs through the
  service pipe so an unprivileged GUI can trigger it.
- **ByeDPI (ciadpi)** is the third Windows engine: installable from Components
  (release asset `byedpi-*-x86_64-w64.zip`, SHA256 checked, rollback supported),
  built-in strategy set (`--split`, `--disorder`, `--fake`, `--oob`, `--auto`),
  and CDPI ByeDPI kit templates. `args::render` enforces loopback
  `-i 127.0.0.1 -p <byedpi_port>` and never applies winws-only hostlist/Lua
  options. The settings screen exposes the SOCKS5 port (default 1080).
- **SOCKS probes:** while ByeDPI is active (or being tested by autoselect), the
  probe client and raw Discord gateway/RTC sockets use
  `socks5h://127.0.0.1:<port>` (reqwest `socks` feature + minimal SOCKS5 CONNECT
  for raw TCP). UDP Discord voice probes are skipped for ByeDPI because
  ciadpi's SOCKS mode only carries TCP; other engines keep the voice checks.
  Probe routing is derived from settings in the GUI process too, so it works
  when the engine is owned by MankaHubd.

## 28. AI Smart DNS и раздел «ИИ» (0.11.0)

- **Ядро** `crates/manka-core/src/ai.rs`: встроенные каталоги Android-версии (13 сервисов, 11 провайдеров, версии 1/3), строгая санитизация id/FQDN/DoH/UDP, выбор только полностью прошедших проверку провайдеров, жёсткий `skipServices` (Zombiez не выбирается для Gemini), ручные закрепления без молчаливой подмены, группировка правил по провайдеру без дублей доменов, генерация аргументов dnsproxy и fingerprints.
- **Пробы**: DNS wire A-запросы через DoH POST (native-tls) и plain UDP; baseline — обычный публичный DoH по IP (`1.1.1.1`/`8.8.8.8`), чтобы при включённом Smart DNS Windows NRPT не подменял контрольный ответ уже активным провайдером (живой тест выявил и исправил этот feedback loop); проверка подмены/sinkhole; HTTPS-проба на возвращённый IP через `ClientBuilder::resolve` с SNI/Host сервиса, HTTP/1.1, отдельным лимитом на заголовок (10 с на чтение, до 2 МБ тела для `title`). Для Gemini читается заголовок после ~0,84 МБ SPA; `trace` проверяет `loc != RU`; `status` принимает 200–399. Правила `--upstream=[/domain1/domain2/]endpoint` обязательно имеют косую черту перед `]` — без неё dnsproxy v0.87.1 завершается с `wrong upstream format`.
- **Упаковка aidns**: официальный `dnsproxy-windows-amd64-v0.87.1.zip` встроен в `manka-core/assets/aidns`, SHA256 архива и exe проверяются при каждом извлечении, лицензия Apache-2.0 и NOTICE поставляются рядом. Во время разработки бинарник запускался только временно на высоком порту `127.61.0.1:15353`; реальные NRPT-правила и адаптерный DNS владельца при разработке не изменялись.
- **MankaHubd** (`src-tauri/src/ai_host.rs`, `ai_nrpt.rs`): владеет процессом dnsproxy на `127.61.0.1:53` и только принадлежащими Manka NRPT-правилами. Процесс запускается скрыто, проверяется контрольным UDP-запросом; только после этого синхронизируются NRPT. Свои правила помечаются `DisplayName/Comment` «Manka AI Smart DNS», снимок GUID хранится в `data/user/ai/nrpt-owned.json`, осиротевшие свои правила подчищаются. Чужие правила читаются, но не изменяются; пересекающийся чужой namespace приводит к пропуску домена и предупреждению. При ошибке добавления свои старые правила восстанавливаются; при отключении/ошибке/остановке службы снимаются только свои. PowerShell вызывается только скрыто через `hidden_tokio_command`, фиксированным скриптом, параметры передаются через env/JSON-файл.
- **Команды службы**: `ai_status`, `ai_apply`, `ai_stop`; `stop_all` и shutdown останавливают aidns и чистят NRPT. Фоновый `ai_supervise` следит за процессом, перезапускает с backoff, после трёх быстрых падений снимает свои правила и оставляет обычный DNS, перезапускает резолвер при смене сети/пробуждении и выполняет автопроверку раз в 30 минут с записью канонического состояния в `data/user/ai/state.json`.
- **GUI**: `commands/ai.rs` — статус, полный прогон с событиями `ai-progress`, включение/выключение, выбор сервисов, pin, свой DoH. `state.json` — канонический отчёт (GUI зеркалит его в `settings.ai_state`, служба может обновлять при закрытом GUI). Все изменения конфигурации валидируются и применяются через `ai_apply`.
- **UI**: `app/src/screens/Ai.svelte` — Aurora/Clay-экран с hero-карточкой, прогрессом, отчётом, способами доступа, списком сервисов с чипами провайдеров и picker-модалкой, авто-проверкой, своим DoH, статусом резолвера и предупреждениями WARP/конфликтов. Добавлена компактная карточка на простом главном экране и пункт «ИИ» в навигации; строки локализованы RU/EN/UK.


## 29. Поиск доменов заблокированного сайта и входа (0.12.0)

- **Многоисточниковый `discover.rs`**: живая страница + Internet Archive Wayback Machine (свежий снимок по `archive.org/wayback/available` → `/<timestamp>id_/<url>`, с gzip/brotli/deflate декодированием через reqwest), плюс пассивные Cert Spotter и HackerTarget hostsearch, когда HTML недоступен или страница дала только собственный домен. Снимок/запросы выполняются параллельно; при заблокированной прямой странице архивная копия не ждёт последовательного таймаута.
- **Страницы входа**: из HTML извлекаются same-site ссылки и формы с login/signin/signup/register/account/authenticate/oauth/sso/session/forgot и т.п.; query/fragment отбрасываются, чтобы не тащить одноразовые redirect-токены. До двух страниц входа читаются напрямую или из архива, их ресурсы и SSO-маркеры объединяются с корнем. Результат содержит `login_urls`, а основные страницы входа идут первыми в `targets`.
- **Ресурсы, а не навигация**: домены берутся из script/link stylesheet/form/iframe/embed/object/img/video/audio/source/CSS url() и инлайн-скриптов только для same-site/auth/captcha. `<a>`-ссылки на другие сайты, `rel=alternate`/canonical/preconnect/prefetch, рекламные сети/аналитика и трекерные пиксели отбрасываются. Скрипты читаемой живой страницы (до 6) дополнительно сканируются на same-site/auth/captcha-хосты; для архивного режима скрипты не дожидаются медленных снимков, поскольку теги ресурсов и SSO-маркеры уже дали домены.
- **Домены**: apex определяется с учётом двухсоставных TLD и shared-hosting суффиксов (`foo.github.io`, `d123.cloudfront.net`, `appspot.com`, `pages.dev`, `vercel.app`, `netlify.app` и др. не расширяются до платформы). Apex покрывает все поддомены сайта; для внешних CDN (`ei.phncdn.com` → `phncdn.com`, `ei.phprcdn.com` → `phprcdn.com`) добавляется их домен. Крупные платформы (Google, Discord, X/Twitter, Facebook, GitHub, Cloudflare, Amazon и др.) не расширяются: например, `accounts.google.com` остаётся точным хостом. SSO-маркеры (`ssoGoogle…`, `ssoDiscord…`, `ssoX…`, `connect.facebook.net`, Turnstile/hCaptcha/reCAPTCHA/Arkose) добавляют соответствующие auth/captcha хосты.
- **Пассивный фолбэк**: Cert Spotter (`/v1/issuances?...&expand=dns_names`) и HackerTarget (`/hostsearch/?q=apex`) фильтруются строго по `host == apex || host.endswith("." + apex)`; source-коды `dns`/`ct` возвращаются в `sources`, а `partial=true` означает, что HTML страницы не был прочитан (но apex и найденные имена всё равно сохранены как сервис).
- **DTO `DiscoveredSite`**: добавлены `sources: Vec<String>` и `login_urls: Vec<String>`, `domains` теперь сжаты до реально покрывающих доменов (apex/CDN/auth-хосты), `hosts` содержит конкретные хосты-источники. UI `Services.svelte` показывает информационный баннер архивного режима, жёлтый фолбэк без HTML, чипы доменов и число страниц входа; при сохранении из целей добавляются только хосты, не покрытые уже найденными доменами.
- **Живая проверка**: `cargo test -p manka-core discover::tests::live_discover_blocked_site_via_archive -- --ignored --nocapture` на заблокированном у провайдера `https://rt.pornhub.com/` вернул 8–9 доменов (`pornhub.com`, `phncdn.com`, при наличии аватаров `phprcdn.com`, Google SSO, Discord, X/Twitter), `login`+`signup` без query, 40 целей без `web.archive.org` и без битых URL с `%22`/обратными слэшами; рекламные сети и региональные алиасы в целях исключены. Время ответа ~18 с из-за архива/страниц входа.


## 30. Сворачиваемая левая панель (0.12.1)

- В `app/src/App.svelte` добавлено состояние `sidebarCollapsed`, сохраняемое в `localStorage["manka.sidebarCollapsed"]` (`1`/`0`), и кнопка `.sidebar-toggle` вверху `aside.sidebar` с новой иконкой `panel-left` (`Icon.svelte`). У кнопки `aria-expanded`, локализованные `aria-label`/`title` (`nav.collapseSidebar` / `nav.expandSidebar`), у свёрнутых пунктов — `aria-label`/`title` с названием раздела.
- Свёрнутое состояние (`.sidebar.collapsed`) задаёт ширину 74 px, центрирует кнопку и пункты навигации, скрывает `.nav-label` и текстовые подписи низа панели, оставляя компактные статусные пилюли с `.mini` (`Обход`/`TG`), переносит `.nav-dot` в угол иконки. Плавность — `width/padding` 0.18 с; общий `prefers-reduced-motion` уже отключает анимацию. На `max-width: 900px` существующий адаптивный режим и раньше принудительно оставлял только иконки, поэтому `.sidebar-head` там скрывается, чтобы не добавлять лишний вертикальный отступ.
- Проверено вживую в установленной 0.12.x: развёрнутое меню 220 px с кнопкой сверху, клик сворачивает до 74 px (только иконки, статусы «Обход»/«TG», активный пункт подсвечен), повторное действие разворачивает обратно; состояние сохраняется в WebView. `npm --prefix app run check` и Vite build зелёные.


## 31. Проверка входа и авторизации в AI Smart DNS (0.13.0)

- **Симптом и причина.** На рабочей машине ChatGPT открывался, но вход обрывался: выбранный Zombiez DNS возвращал один edge-IP `138.249.199.193` для `chatgpt.com`, `auth.openai.com`, `auth0.openai.com` и `api.openai.com`. Этот edge отдавал валидный сертификат только для `chatgpt.com`; TLS для `auth.openai.com` падал с ошибкой имени сертификата. Старая проверка `ai::check` проверяла HTTPS только для `probeHost` (`chatgpt.com`), а остальные домены — лишь на отличие DNS-ответа, поэтому Zombiez получал `ok=true` и выбирался по самой низкой задержке.
- **Какие домены проверяются.** `probe_domains()` в `crates/manka-core/src/ai.rs` добавляет к `probeDomains`/`probeHost` все домены сервиса с label-ами `auth`, `auth0`, `accounts`, `login`, `signin`, `sign-in`, `sso`, `oauth`, `oauth2`, `authentication`, `identity`, `idp` и префиксами `auth-`/`auth0-`/`login-`/`signin-`. Для ChatGPT это 5 проверок: `chatgpt.com`, `api.openai.com`, `cdn.oaistatic.com`, `auth.openai.com`, `auth0.openai.com` (встроенный `assets/ai-services.json` также дополнен двумя auth-доменами). Автоматически покрываются `auth.grok.com`, `prod.authentication.cursor.sh` и аналогичные домены других сервисов.
- **DNS + TLS/HTTP.** После проверки DNS-покрытия для каждого домена, кроме `probeHost`, параллельно запускается `secondary_probe`: `https_probe` с привязкой к IP провайдера, SNI/Host нужного домена и валидацией сертификата `native-tls`. Auth/SSO-домены проверяются в режиме `status` (GET `/`, ожидается 2xx/3xx), API/CDN-домены — в новом режиме `reachable` (достаточно любого HTTP-ответа после валидного TLS: корень API может вернуть 421/404). Ошибка возвращается в формате `домен: причина`, например `api.openai.com: HTTPS не подключился: ...`; частичное DNS-покрытие перечисляет пропущенные домены.
- **Версия отчёта.** В `AiState` добавлено поле `check_version` (`checkVersion: 2` в JSON/TS, константа `AI_CHECK_VERSION`). `read_state()`/`effective_state()`/`chosen_for()` не используют снимки с другой версией; `sanitize_ai_settings` очищает старый `settings.ai_state`. `ai_supervise` в `src-tauri/src/hubd.rs` видит устаревший/пустой текущий state и при `ai_auto_check` сразу запускает `ai::check`, не дожидаясь 30-минутного интервала. Пока fresh state не получен, `build_rules` пуст: aidns останавливается, старые NRPT-правила Manka снимаются, обычный DNS продолжает работать.
- **Сброс кэша.** `dns::flush_dns_cache()` (скрытый `ipconfig /flushdns`) вызывается `AiHost` после успешного запуска/синхронизации NRPT и при остановке резолвера, чтобы клиент не использовал закэшированный IP/соединение предыдущего провайдера.
- **Discovery SSO.** В `discover.rs` `auth_or_challenge_host` и `detect_sso_hosts` расширены маркерами Microsoft (MSAL/msauth/login.microsoftonline.com/login.live.com), Telegram Login (`oauth.telegram.org`, `telegram-widget.js`), Steam OpenID, Twitch OAuth, GitHub/GitLab OAuth, Spotify, Patreon, LinkedIn, VK, Yandex и Funcaptcha. Это дополняет уже находимые Google/Discord/X/Facebook/Apple и капчи; внешние страницы входа по-прежнему не добавляются в probe targets, только их хосты в домены обхода.
- **Живая проверка.** Временный интеграционный прогон `ai::check` для ChatGPT и Claude на этом ПК: ChatGPT `checkVersion=2`, 5 проверок на провайдера; Zombiez `ok=false` (`частично 3/5: ...`), Zapret/GeoHide EU отклонены на TLS `api.openai.com`, выбран GeoDema (708 мс, GB). Claude: 2 проверки, отклонены Dagami (TLS timeout `api.anthropic.com`), Tamaev, Zapret, GeoHide EU, Zombiez; выбран Pereval (432 мс). После установки локальной 0.13.0 вживую проверено: MankaHubd увидел state без `checkVersion`, остановил aidns, через ~27 с завершил `ai_auto_check` (4 сервиса, working 4), записал `checkVersion=2`, поднял dnsproxy с новым cfg `f4320ab45a5ae5dd` и NRPT; GUI зеркалил отчёт в `settings.ai_state`. Итог: ChatGPT — Pereval (747 мс; Zombiez 3/5: `cdn.oaistatic.com, auth0.openai.com`), Claude — GeoDema (420 мс), Gemini — MagicDNS (985 мс), Perplexity — Zapret DNS (400 мс). Системный DNS для доменов ChatGPT вернул `144.31.159.214`; curl без `-k`: `chatgpt.com/` 200, `auth.openai.com/` и `/log-in` 200, `auth0.openai.com/` 302, `api.openai.com/` 421, `cdn.oaistatic.com/` 404, у всех `ssl_verify_result=0`; страница `/log-in` содержит форму входа OpenAI.


## 32. Диагностика IP-блокировки при подборе сайта (0.13.1)

- **Почему Pornhub получал 72%.** Пользовательский сервис сохранял 40 целей: главную/входы на `pornhub.com` и десятки статических файлов `ei.phncdn.com`. При подборе базовый и кандидатные замеры шли по всем URL; CDN отвечал, поэтому кандидат набирал 72% и применялся, хотя ни один адрес `pornhub.com` не подключался. Проверка: `pornhub.com`, `www.pornhub.com`, `rt.pornhub.com` → `66.254.114.41` через системный DNS, Cloudflare, Google и AdGuard; TCP 80/443 к этому IP даёт timeout (трассировка обрывается после hop 10.66.0.2), тогда как `ei.phncdn.com` → `64.210.156.21` и другие A-записи подключаются за ~50 мс, XHamster/XVideos открываются. Это IP/маршрутная блокировка, не DPI-сигнатура: WinDivert-десинк не может открыть TCP-соединение к недоступному адресу, нужен WARP/VPN/туннель.
- **Новый зонд `probe::diagnose_ip_block(url, timeout_sec)`** (`crates/manka-core/src/probe.rs`): парсит URL, резолвит хост через `tokio::net::lookup_host` (таймаут 4 с), собирает уникальные IP, параллельно пробует сырой `TcpStream::connect` на порт URL (2–4 с на адрес). `None` при ошибке DNS, пустом списке или если хотя бы один IP принял TCP; `Some(IpBlockInfo { url, host, ips })` только когда все адреса недоступны. Структура `IpBlockInfo` — в `model.rs` (TS генерируется ts-rs).
- **Ранний выход в `autoselect::run`.** Для сервисного запуска (`AutoRequest.service_id`) до базового промера и перебора кандидатов определяется главный URL: для `custom:<id>` — `settings.custom_services[id].url`, для встроенной группы — первый URL `TARGET_GROUPS`. Если `diagnose_ip_block` вернул данные, `AutoState.phase="done"`, заполняются `ip_block` и технический `error`, история не пишется, ни один кандидат не тестируется и не предлагается. При обычной DPI-блокировке (TCP проходит, TLS/SNI/HTTP — нет) зонд возвращает `None`, подбор идёт как раньше.
- **UI `Auto.svelte` + i18n.** При `auto.ip_block` показывается красный баннер с ключом `auto.ipBlocked` (RU/EN/UK) с `{host}` и списком `{ips}`, кнопки «Применить»/«Собрать» отключены. Старый `auto.error` остаётся для прочих ошибок. Общий глобальный подбор не затрагивается.
- **Проверка.** Юнит-тесты: `probe::tests::ip_block_diagnosis_distinguishes_open_and_closed_tcp` (открытый локальный порт → `None`, закрытый → `Some` с `127.0.0.1`), `autoselect::tests::scoped_primary_url_prefers_custom_service_url`. Живая проверка на 0.13.1: «Подобрать» для `pornhub` возвращает `ip_block.host=pornhub.com`, `ips=["66.254.114.41"]` и локализованный баннер без процентов-кандидатов.


## 33. Разбор тем 4PDA и обновление каталогов Smart DNS (0.14.0)

- **Источники.** Прочитаны все страницы тем 4PDA: «Искусственный Интеллект Нейросети | Первая помощь» (`showtopic=1077922`, 1339 страниц, 26 775 сообщений) и «DNS Club» (`showtopic=1117490`, 135 страниц, 2682 сообщения). HTML декодирован из windows-1251, посты извлечены в `%TEMP%\opencode\4pda-data`; первая тема — общий поток об ИИ-приложениях/моделях/лимитах, вторая — живой каталог Smart DNS/DoH/DoT/DoQ-сервисов и их сбоев.
- **Что популярно в ИИ-теме.** После ChatGPT/Gemini/Claude по упоминаниям идут DeepSeek (~730), Qwen (~461), OpenRouter (154), Kimi (100), Grok, Mistral, Cursor, OpenCode, Antigravity, Hugging Face. Тема подтверждает спрос на DeepSeek/Qwen/OpenRouter, но не содержит стабильных списков их доменов для Smart DNS.
- **DNS Club, декабрь 2026.** GeoHide US/EU и старый MagicDNS:8443 в живой проверке не прошли; появились/актуализировались `api.magicinfo.art`, `api.magicinfo.art:8443`, `luma.dagami.ru`, `lunemi.ru`, `dns2.xrock.cc`, `dns.weavevpn.com`, `sync.bezmezhau.com`. SmartDNS Manager использует резервные серверы, DoT/DoQ/DoH3 и автоматическое переключение; Manka пока расширяет пул независимых DoH/UDP-кандидатов и проверяет их HTTPS-пробами.
- **Провайдеры (`assets/ai-providers.json` v4, 16 узлов).** Добавлены `magicinfo` (MagicInfo DNS), `magicinfo_8443`, `dagami_luma`, `lunemi`, `xrock_de` (Rock Black DNS DE), `weave` (Weave VPN DNS), `bezmezhau_sync`. Удалены `geohide_us`, `geohide_eu`, `magicdns_8443` — на этой сети не проходили проверку/зависали. Временный live-прогон 4PDA-кандидатов: MagicInfo 5/5 FI, MagicInfo8443 5/5 FI, Dagami Luma 5/5 US, Lunemi 5/5 DE, Rock Black DE 5/5 DE, Weave 5/5 DE, Bezmezhau Sync 5/5 NL для ChatGPT; для Claude все семь новых узлов прошли 2/2.
- **Сервисы (`assets/ai-services.json` v2, 15 сервисов).** ChatGPT 16→30 домен (openai.com, cdn.openai.com, videos.openai.com, sora.com/sora.chatgpt.com, operator/webrtc.chatgpt.com, android/ios/tcr9i/desktop.chat.openai.com, cdn.auth0.com, android.apis.google.com). Gemini 33→63 домена (alkalicore/waa/people/developerprofiles/appcatalyst/cloudaicompanion/signalera-pa.clients6.google.com, antigravity-pa, ai.studio, notebook*, labs.google.com, flowmusic.app, opal.*, playground.google, deepmind.*). Добавлены `openrouter` (openrouter.ai, www.openrouter.ai; probe openrouter.ai) и `qwen` (qwen.ai, www/chat.qwen.ai, qwenlm.ai, www/chat.qwenlm.ai; probes chat.qwen.ai, chat.qwenlm.ai), оба `default=false`.
- **Что проверено для новых сервисов.** OpenRouter в финальном каталоге прошёл 9 узлов (dagami, pereval, zapret, bezmezhau, magicdns, magicinfo_8443, dagami_luma, lunemi, bezmezhau_sync; автоматически выбран Lunemi ~0.4 с). Qwen прошёл 4 узла (zapret, bezmezhau, lunemi, bezmezhau_sync; выбран Lunemi ~0.6 с). DeepSeek из 16 узлов подменивал только Zombiez (остальные вернули обычный DNS), Kimi — никто, Mistral — HTTP 403 на корне/таймаут API; эти сервисы сознательно не добавлены.
- **Версии каталогов.** `catalog_from_settings` теперь использует закэшированные удалённые services/providers только если их `version` ≥ версии встроенных (`builtin_versions()`, сейчас 2/4). Иначе берутся встроенные. Это не даёт старому кэшу v1/v3 скрывать новые домены/провайдеров до суточного обновления. `AI_CHECK_VERSION` поднят до 4, а `AI_PROBE_CONCURRENCY` снижен с 12 до 6 (каждая проверка сама делает параллельный DNS/TLS-фан-аут; 12 таких проверок одновременно перегружали канал и давали ложные таймауты на полном каталоге). После обновления state прежних версий считается устаревшим и `ai_supervise` сразу запускает новую проверку.
- **Таймаут чтения тела.** `read_stream_until` ограничен абсолютным потолком `timeout_ms * 3` (30 с при основном лимите 10 с), при этом per-chunk таймаут сохранён для медленной Gemini SPA. Провайдер, присылающий чанки бесконечно, больше не может навсегда занять задачу проверки.
- **Тесты.** `builtin_catalog_valid_and_complete` проверяет 15 сервисов, 16 провайдеров, новые домены и endpoint'ы; `older_cached_catalog_does_not_hide_new_builtin_providers` — приоритет версий; `auth_domains_are_included_and_verified_beyond_landing_page` — статические CDN-хосты (`cdn.*`, `static.*`, `assets.*` и т.п.) маршрутизируются, но не считаются auth-эндпоинтами и не отбраковывают провайдера. Живая автопроверка установленной 0.14.0 завершилась за ~34 с: state `checkVersion=5`, working 4/4 — ChatGPT→Weave VPN DNS (552 мс; 13 рабочих узлов), Gemini→Lunemi (982 мс; 4 рабочих узла), Claude→Zombiez (366 мс; 14), Perplexity→Rock Black DNS DE (357 мс; 12). dnsproxy: 4 правила, 103 домена, cfg `71fa887ac69278eb`; `auth.openai.com/log-in` → 200 с валидным TLS. В UI «ИИ» появились OpenRouter и Qwen (выключены по умолчанию).


## 34. Чистый DNS для Meta Horizon Link (0.14.1)

- **Симптом и причина.** 19.12.2026 Meta Horizon Link показывал «Невозможно подключиться к серверам Meta… Откройте meta.com и войдите». `C:\Users\ivalu\AppData\Local\Oculus\Service_2026-12-19_23.22.11.txt` (OVRServer) за 100 секунд содержал 284 ошибки `CURLcode 6 Could not resolve host: graph.oculus.com`, а также `www.facebook.com` и `edge-mqtt.facebook.com`. Системный резолвер провайдера для `*.oculus.com`, `*.facebook.com`, `*.oculuscdn.com` и CDN возвращал только CNAME/пустой ответ (для root `oculus.com` при этом отдавался A-адрес). Публичный DoH (`1.1.1.1`/`8.8.8.8`) возвращал реальные anycast-площадки Meta; TCP 443 и TLS с исходным SNI к ним проходили, то есть это DNS-фильтрация, а не IP-блокировка и не DPI. Ошибка про драйвер NVIDIA в красной плашке — отдельное предупреждение клиента; вход и загрузка контента падали именно из-за имён.
- **Почему не хватало PAC.** `whatsapp_media.rs` публикует AutoConfigURL и умеет туннелировать WhatsApp/Instagram. Нативный OVRServer использует libcurl/`getaddrinfo` и PAC не применяет; Electron-клиенту PAC тоже не помогает, пока системный DNS не вернёт адрес. Принудительное включение `UseSystemProxy`/`CacheSystemProxy` в `HKLM\SOFTWARE\WOW6432Node\Oculus VR, LLC\Oculus\Config` и статического `ProxyServer` в диагностическом эксперименте заставило API-часть ходить через прокси, но MQTT `edge-mqtt.facebook.com` всё равно падал с Lookup error. Чистый DNS исправил и API, и MQTT без правок реестра Oculus.
- **Отдельный резолвер.** `manka-core` уже содержит проверенный AdGuard dnsproxy v0.87.1. `MetaDnsHost` (`src-tauri/src/meta_dns.rs`) запускает второй экземпляр только на `127.61.0.2:53` (AI Smart DNS остаётся на `127.61.0.1:53`) с системными `--bootstrap` и публичными DoH `https://1.1.1.1/dns-query`, `https://8.8.8.8/dns-query`. Процесс скрытый (`hidden_tokio_command`), stdout/stderr — `data/logs/meta-dns-process.log`, события — `data/logs/meta-dns.log`. Перед синхронизацией правил выполняется контрольный UDP-запрос. При падении процесса правила сначала снимаются, затем backoff 30→60→120→240→480 с; при смене сети dnsproxy перезапускается для сброса GeoDNS-кэша; после успешного старта/снятия вызывается `flush_dns_cache`.
- **NRPT только для Meta.** `src-tauri/src/meta_nrpt.rs` добавляет одно правило `DisplayName=Manka Meta DNS`, `Comment=Manka Meta DNS; managed by Manka`, `NameServers=127.61.0.2` для корней и поддоменов `oculus.com`, `oculuscdn.com`, `meta.com`, `facebook.com`, `facebook.net`, `fbcdn.net`, `fbsbx.com`. Глобальный DNS адаптера, файл hosts и чужие правила не изменяются. Снимок GUID/labels лежит в `data/user/meta/nrpt-owned.json`. Правило принадлежит Manka только при точном имени или comment-префиксе с точкой с запятой; похожие диагностические правила и `Manka AI Smart DNS` считаются чужими. Пересекающийся чужой namespace пропускается, при занятии всех корней dnsproxy останавливается и правило Manka не создаётся. PowerShell вызывается только скрыто фиксированным скриптом, идентификатор правила проверяется как GUID; данные передаются через env/JSON-файл.
- **Настройки и служба.** `Settings.meta_horizon_dns` (bool, по умолчанию `true`; отсутствующее поле старого settings.json означает `true`, явный `false` сохраняется). Настройка не зависит от `enabled`, `meta_pac_enabled` и AI. MankaHubd получил поле `Hub.meta_dns`, фоновый `meta_dns_supervise` (опрос раз в 4 с), команду `meta_dns_apply` для снятия hold после прошлого `stop_all` и очистку в `shutdown`/`stop_all`; GUI вызывает `hub_client::meta_dns_apply()` при старте, полный uninstall дополнительно вызывает `meta_nrpt::clear_owned` только для своих правил. Официальный установщик ставит обновлённый `manka.exe --hubd`; без службы новый DNS-режим не активируется.
- **UI и i18n.** В «Настройки → Обход» рядом с PAC добавлен чекбокс «Локальный DNS для Meta Horizon Link» с пояснением; строки добавлены в RU/EN/UK (`settings.metaHorizonDns`, `settings.metaHorizonDnsDesc`), `Settings.ts` перегенерирован. Существующие подписи/переключатели WhatsApp/Instagram не менялись.
- **Тесты.** `meta_dns::tests::{dedicated_loopback_and_roots_do_not_overlap_ai,dnsproxy_uses_public_doh_on_meta_loopback,backoff_is_bounded}`; `meta_nrpt::tests::{script_is_fixed_and_never_contains_a_server_or_user_text,diagnostic_lookalike_is_foreign_not_owned,own_rule_is_kept_when_namespaces_match,unrelated_foreign_and_ai_rules_are_not_modified}`; `settings::tests::meta_horizon_dns_defaults_on_for_existing_settings`. Проверки: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p manka-core --lib` (195 passed, 7 ignored), `cargo test -p manka --lib` (22 passed, 1 ignored), `npm --prefix app run check` (0 errors/warnings), `node scripts/gen_types.mjs --check`.
- **Живая проверка 0.14.1 на этом ПК.** После установки официального локального установщика `manka.exe` и служба сообщают 0.14.1; в `hubd.log` — `service started, version 0.14.1`, `meta_dns_apply pid=41208: enabled=true`; `meta-dns.log` — `metadns ready: pid=52428, NRPT rules owned=1`, рядом работают AI dnsproxy на `127.61.0.1` и Meta dnsproxy на `127.61.0.2`. Системный `Resolve-DnsName` для `graph.oculus.com`, `edge-mqtt.facebook.com`, `www.facebook.com`, `www.oculus.com`, `auth.meta.com`, `meta.graph.meta.com`, `scontent-arn2-1.xx.fbcdn.net` вернул публичные адреса Meta. После чистого перезапуска `OVRService` и `Client.exe`: свежий `Service_2026-12-19_23.52.56.txt` — `network_error_lines=0`, `Friends fetched successfully`; окно Meta Horizon Link (1024×768) показывает вход в аккаунт и живую ленту с Bigscreen/VRChat, без ошибки подключения. После переключения `meta_horizon_dns=false` через settings.json в течение ≤4 с: `metadns stopped`, процесс `127.61.0.2` завершён, правило Meta удалено, AI-правило (GUID `{F9139BD8-ACF0-4D06-8155-672C87DDCA39}`) и AI dnsproxy живы, `graph.oculus.com` снова не резолвится, `auth.openai.com` резолвится. После `true`: новый процесс, новое правило с другими публичными IP, вновь чистый перезапуск OVR дал ноль сетевых ошибок и загруженную главную. Сохранены: `active=user-composite-7420f650f4724f91`, targets, custom BeatSaver.com/pornhub, AI ChatGPT/Gemini/Claude/Perplexity, WARP split off, Meta PAC on. Временные диагностические NRPT-правило и тестовый Node-прокси удалены; реестр Oculus и статические ProxyServer после эксперимента возвращены в исходное состояние.


## 35. Вкладка «Приложения»: инвентарь ПК и сетевые профили (0.15.0)

- **Зачем.** Пользователь попросил не только сервисы, но и отдельную строку/вкладку установленных приложений в «Подборе и стратегиях»: просканировать компьютер, найти заблокированные программы и подбирать для них обход. Старые `app_rules` в «Настройки → Приложения» оставались лишь автоматизацией включения общего обхода по запущенному процессу; они переименованы в «Автозапуск по приложениям» и ссылаются на новую вкладку.
- **Граница возможностей.** Штатный `winws2` не фильтрует пакеты по PID; обещать per-process DPI-обход нельзя. Поэтому приложение получает **сетевой профиль по доменам**, как сервис: для известных приложений заданы публичные проверочные URL и домены, по которым уже работает существующий `autoselect`/`compose`. Для неизвестных программ Manka честно показывает «профиль не определён» и не угадывает блокировку по строкам бинарника.
- **Сканер (`crates/manka-core/src/apps.rs`, `scan_installed`).** Читает uninstall-ключи HKLM 64-bit, HKLM WOW6432Node и HKCU через скрытый фиксированный PowerShell-скрипт (таймаут 20 с), только метаданные: DisplayName, Publisher, DisplayVersion, InstallLocation, DisplayIcon, SystemComponent, ParentKeyName, ReleaseType. Ничего не запускает и не отправляет инвентарь в сеть. `parse_registry_inventory` тестируется на JSON-форме; `executable_from_icon` снимает кавычки и `,0`-индекс, `clean_text` убирает управляющие символы (в реестре встречались NUL в локализованных именах).
- **Фильтр.** Исключаются SystemComponent/ParentKeyName/Update/Hotfix, runtime/redistributable/.NET/VC++/SDK/WebView/драйверы/чипсеты/аудио/локализованные служебные пакеты NVIDIA и Autodesk, обновления и утилиты удаления; дубли `имя|издатель` схлопываются. Это фильтр отображения, реестр не изменяется. На рабочем ПК из 384 сырых записей после системных флагов/дублей осталось 128, после фильтра — 58 пользовательских программ; в «Остальных» 53, распознано 5: Discord (`dpi`, ключ `discord`), Steam (`dpi`, ключ `app:steam`), Google Chrome (`browser`), Meta Horizon Link (`meta`), Telegram Desktop (`telegram`). Сканирование занимает доли секунды после запуска PowerShell.
- **Встроенный каталог.** `APP_PROFILES` в `apps.rs`: Discord; Steam; Spotify; Epic Games Launcher; Roblox; Slack; Zoom Workplace; GitHub Desktop; Meta Horizon Link; WhatsApp; Telegram Desktop; ChatGPT; Claude; браузеры Chrome/Edge/Firefox/Yandex/Opera/Brave/Vivaldi. Каждый профиль содержит шаблоны имени/издателя/exe, `kind`, URL и домены; совместимые с сервисами приложения переиспользуют id и домены `TARGET_GROUPS` (`discord`), новые — `profile_key=app:<id>`. Каталог консервативный: адреса взяты из публичных страниц/API, а не из догадок; неизвестные программы не получают фиктивный профиль. Позже каталог можно вынести в обновляемый asset по образцу AI-каталогов.
- **IPC и безопасность.** `InstalledApp` (`Serialize/Deserialize/ts-rs`) и команда `scan_installed_apps` зарегистрированы в Tauri; GUI вызывает `api.scanInstalledApps()`. Команда `running_apps` для старых правил сохранена. Проверка приложений использует существующий `probe_targets` только по URL, пришедшим из закрытого Rust-каталога, а не из пользовательского ввода. `primary_url_for_profile_key("app:steam")` участвует в существующей ранней диагностике IP-блокировки `scoped_primary_url`; `scoped_primary_url_prefers_custom_service_url` покрывает `app:steam`.
- **Store/UI (`app/src/screens/Apps.svelte`, `Bypass.svelte`).** В `BypassTab` добавлен `apps` (сохраняется в `localStorage`), четвёртая кнопка «Приложения». Store держит инвентарь, флаг сканирования, прогресс и результаты проверки между переключениями вкладок. При первом открытии `onMount` запускает скан; после инвентаря до трёх приложений одновременно проверяются через `probeTargets` (только известные сетевые профили; браузеры/Telegram/AI показывают управляемый статус без ложного DPI-подбора). Карточка-сводка: установлено, сетевым профилем, заблокировано. Основная колонка — распознанные приложения с бейджем статуса, назначенной стратегией/временем, кнопками «Адреса» (результаты по каждому URL), «Проверить», «Подобрать»; браузер ведёт к сервисам. Вторая колонка — «Остальные установленные программы» с раскрытием и пояснением, что неизвестный профиль не означает «работает» или «заблокировано». Для `dpi` кнопка «Подобрать» запускает `startAuto({id:profile_key,label:имя,targets,domains,returnTab:"apps"})` и переключает на «Автоподбор»; после «Профиль» `composeAuto` возвращает на вкладку `apps` (для сервисов — по-прежнему `services`). `AutoScope.returnTab` — только клиентское поле.
- **Профиль приложения.** `compose_service_strategy` уже принимает произвольный валидированный id (допускает `:`); `composeAuto` передаёт `profile_key` и домены приложения. Сохранённый композит содержит узкое TLS-правило по этим доменам, общий обход сохраняется. Для Discord ключ совпадает с сервисом, поэтому профиль виден и в «Сервисах», и в «Приложениях». `app:steam` — только в «Приложениях». Записи лежат в `settings.service_profiles`; при замене общей стратегии/глобальном автоподборе очищаются существующим кодом.
- **i18n.** Новые ключи `bypass.tabApps`, `apps.*` (сканирование, сводка, статусы, подсказки для браузера/Meta/Telegram/AI, кнопки, остальные программы) и обновлённые `settings.tabApps/apps/appsDesc/appsNote` добавлены в `ru`, `en`, `uk`. Сгенерирован `InstalledApp.ts` и `index.ts`.
- **Тесты.** В `manka-core::apps::tests` шесть быстрых тестов: уникальность каталога/валидность kind, распознавание Horizon/Discord/Steam/браузера/Telegram и отсутствие ложного Steam для WizTree, фильтр update/runtime/драйверов/вендорских компонентов и дублей, namespace `app:steam` + primary URL, JSON/DisplayIcon. Плюс read-only `#[ignore]` живой `live_scan_inventory_readonly` (на ПК 58 программ; запускался вручную). `autoselect::tests::scoped_primary_url_prefers_custom_service_url` расширен проверкой `app:steam`. Итог: `cargo test -p manka-core --lib` — **201 passed, 8 ignored**; `cargo test -p manka --lib` — **22 passed, 1 ignored**; `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `npm --prefix app run check` — чисто; `gen_types` — 62 типа.
- **Живая проверка 0.15.0.** Официальный локальный установщик 0.15.0 установлен поверх 0.14.1, служба и GUI показали 0.15.0. Вкладка «Приложения» автоматически отсканировала ПК, показала «Установлено: 58 · Сетевой профиль известен: 5 · Заблокировано: 0», Discord/Chrome/Meta Horizon Link/Steam/Telegram, все с корректными статусами и локализованными подсказками; «Показать остальные (53)» раскрывает остальные программы. Проверено при 1182×802 и 780×520 — карточки, кнопки и строки не обрезаются по горизонтали. Для Steam нажатие «Подобрать» запустило точечный прогон `Подбор только для «Steam»: 3 целей` (history run `1797716295382`, 7 стратегий) и завершилось победителем 100%; нажатие «Профиль» создало «Композит · Steam» и вернуло на вкладку «Приложения», где Steam получил бейдж `100%` и имя стратегии. Проверочный профиль затем полностью откатан: удалена только созданная стратегия `user-composite-551fdf86e493bd53`, очищена запись `app:steam`, восстановлены исходная активная `user-composite-7420f650f4724f91` («Композит · pornhub», 72%), четыре исходных `service_profiles`, `network_profiles`, история из 28 прогонов и `presets.json`. После перезапуска службы и GUI снова активна исходная стратегия, работают `winws2`, Telegram-прокси и оба `dnsproxy`; пользовательские настройки, BeatSaver.com/pornhub, AI и Meta DNS сохранены. При проверке восстановления был ошибочно записан неверный тип полей watchdog; ошибка сразу обнаружена по `app.log`, файл восстановлен из автоматической копии, бэкап удалён, парсинг подтверждён запуском службы и живого движка.

## 36. Оптимизация 0.16.0 и практичный трей

- **Настройки.** `Settings::load` возвращает `LoadedSettings { settings, recovery }`. Повреждённый/нечитаемый `settings.json` остаётся на месте, копируется как `settings.corrupt-<дата>.json` для разбора, а GUI показывает баннер «Файл настроек повреждён»: восстановить последнюю рабочую копию `settings.json.bak` (если она разбирается) или явно сбросить настройки. Пока recovery не закрыт, `persist_settings` отвечает ошибкой и не перезаписывает файл. `Settings::save` перед изменением сохраняет предыдущий валидный файл в `.bak`. При старте `settings.json` и `effective-hostlist.txt` записываются только при реальных изменениях (`write_json`/`rebuild_effective` сравнивают содержимое).
- **DNS-стек.** Удалены `dns_server.rs`, Tauri-команды `commands/dns.rs`, экран `Dns.svelte`, локальный DNS-резолвер в `hubd`, `hosts_load/save`, системное применение DNS/DoH и IPv6-переключатель. В `crates/manka-core/src/dns.rs` остались только `DnsBackup`, `restore_dns`, восстановление IPv6 и `flush_dns_cache`. Если у пользователя остался активный `dns_backup`/`ipv6_mode != default`, GUI при старте через службу (или напрямую с правами администратора) восстанавливает исходное состояние и очищает backup; служба также пробует восстановление при старте, а `full_uninstall` — перед удалением данных. Ошибка сохраняется в лог и повторяется при следующем запуске.
- **Один dnsproxy для AI и Meta.** `src-tauri/src/ai_host.rs` теперь содержит `DnsHost`: один проверенный `dnsproxy.exe` на `127.61.0.1:53` (args из `ai::dnsproxy_args`, публичные DoH `1.1.1.1`/`8.8.8.8`). `meta_dns.rs` удалён. Флаги `ai_on = enabled && ai_enabled && !ai_hold`, `meta_on = meta_horizon_dns && !meta_hold`; если AI выключен или bypass выключен, процесс остаётся для Meta и наоборот. При падении/ошибке старта/смене сети процесс перезапускается с backoff 30→480 с, а принадлежащие Manka NRPT-правила снимаются, чтобы не указывать на мёртвый loopback. `nrpt.rs` — единственная реализация NRPT-планирования и PowerShell-вызовов; у AI и Meta разные `NrptOwner` (display name, comment-префикс, каталог снимка `user/ai/nrpt-owned.json` / `user/meta/nrpt-owned.json`), но общий сервер `127.61.0.1`. `plan_nrpt_for` параметризован владельцем; правило AI никогда не удаляется синхронизацией Meta и наоборот. Логи: `logs/dns-host.log` и `logs/dns-host-process.log`; старые `ai.log`/`meta-dns.log` остаются только историческими файлами.
- **Модульность.** `crates/manka-core/src/ai/` разбит на `mod.rs` (типы/константы и тесты), `catalog.rs` (каталог, санитизация, выбор провайдера), `rules.rs` (правила/аргументы dnsproxy, fingerprints, извлечение встроенного бинарника), `dns_wire.rs` (DNS wire/DoH/UDP), `probe.rs` (HTTPS-пробы, проверка сервисов, обновление каталога), `nrpt_plan.rs` (чистое планирование NRPT). Публичный API `manka_core::ai::*` сохранён; внутренние помощники используются тестами. `base64` выровнен до `0.23.1` (как у reqwest).
- **Надёжность.** `serve_client` в `hubd.rs` читает не более 256 КБ запроса named pipe (`take(MAX_REQUEST_BYTES+1)`) и отклоняет превышение; `append_log` не удаляет содержимое при превышении 4 МБ, а раз в 64 записи ротирует его в `<имя>.old` без `metadata()` на каждую строку. Удалены мёртвые `tgws_link` (Tauri/core) и старый экран настроек приложений; автоматизация `app_rules` перенесена в карточку «Приложения» вкладки `Bypass → Apps`.
- **Тесты.** Добавлены `ai_host::tests` (общий bind/порт, признаки включения, backoff), `nrpt::tests` (владение, конфликты, чужое правило AI не удаляется), `hubd::tests` (лимит pipe, backoff), `background::tests` (сопоставление правил приложений), `whatsapp_media::tests` (PAC для WhatsApp/Instagram, разбор заголовков, решение по `ProxyEnable`), `state::tests` (блокировка записи при recovery), `settings::tests::corrupt_settings_are_preserved_for_explicit_recovery` (битый файл, `.bak`, отсутствие ложного restore), `dns::tests`, `util`/`lists` проверяются существующими тестами. Отчёт для релиза: `cargo test -p manka-core` — 195 passed, 5 ignored; `cargo test -p manka --lib` — 29 passed; clippy/fmt/svelte-check/gen_types — чисто.
- **Трей 0.16.0.** `TrayPanel.svelte` использует собственный класс `.tray-switch` вместо глобального `.switch` (тот рисует `::after`-кнуб и давал второй белый кружок). Панель увеличена до 372×540: добавлены выбор активной стратегии текущего движка и кнопка «Проверить», вызывающая `watchdog_check_now` и показывающая реальный результат/ошибку в панели; тосты и ошибки отображаются под переключателями. Остальные действия — питание обхода, Telegram, WARP, «Подобрать» (открывает экран автоподбора), «Монитор», «Настройки», открытие главного окна и выход — остались компактными.

## 37. Автопроверка AI Smart DNS перенесена в GUI-процесс

- **Причина.** Автопроверка провайдеров ИИ (`ai_auto_check`, раз в 30 минут) выполнялась в `hubd::dns_supervise` — в службе `MankaHubd` (LocalSystem). Проба шлёт за секунды десятки сырых DNS/DoH-запросов к 16 резолверам; «Анализ поведения» Kaspersky Endpoint Security (PDM) трижды (11:28, 11:58, 13:49) признал `manka.exe --hubd` как `PDM:Trojan.Win32.Generic`, убил процесс и откатил действия службы: удалил службу `MankaHubd`, задачу «Manka» и ярлык. Ручная проверка в GUI (`manka.exe`, пользовательская сессия) KES не триггерила.
- **Что изменено.** Из `hubd.rs` удалён блок автопроверки (и поле `ai_check_running`); служба только применяет выбранное через `ai_apply`. Автопроверка вынесена в новый `src-tauri/src/ai_auto.rs`: фоновая задача GUI раз в минуту проверяет условия (`enabled && ai_enabled && ai_auto_check`, есть выбранные сервисы, движок запущен, служба активна) и, если с `checked_at` прошло ≥30 минут или версия проверки устарела, вызывает `commands::ai::run_ai_check(..., "auto")`. Ручная команда `ai_check` использует ту же функцию. Общий `static AI_CHECK_RUNNING` не даёт автопроверке и ручной проверке идти одновременно.
- **Компромисс.** При закрытом GUI (только служба в трее) автопроверка не выполняется — применённый провайдер продолжает работать, проверка возобновляется при запуске GUI. Лог прежний: `ai_auto_check: started` / `checked N service(s), working M`.
- **Что остаётся.** KES по-прежнему детектит `WinDivert64.sys` как `not-a-virus: RiskTool.Multi.WinDivert` (сигнатурный рисктул, как у всех zapret/GoodbyeDPI) — кодом это не лечится: нужна подпись/whitelist Kaspersky или исключение в политике.

## 38. Антивирусная гигиена, отдельная служба manka-hubd, Material 3 Soft и модульный трей (0.18.0)

- **Разделение бинарников (`manka.exe` и `manka-hubd.exe`).** Служба `MankaHubd` вынесена в отдельный чистый Rust-крейт `crates/manka-hubd`. `manka.exe` остался обычным непривилегированным GUI на Tauri/WebView2 без service entry point и прав LocalSystem; установщик NSIS (`src-tauri/nsis/hooks.nsh` + `scripts/build_bundle.mjs`) ставит и регистрирует `manka-hubd.exe`.
- **Устранение поведенческих триггеров Endpoint Security (глобально для всех ПК):**
  - удалён `include_bytes!` архива `dnsproxy-windows-amd64-v0.87.1.zip` из бинарника (сигнатура dropper): архив вынесен во внешний ресурс `resources/aidns/` с той же проверкой SHA256 и fallback-загрузкой с GitHub;
  - удалены все скрытые вызовы `powershell.exe -ExecutionPolicy Bypass` и `ipconfig /flushdns`: `crates/manka-core/src/nrpt.rs` управляет NRPT напрямую через Win32 Registry API (`DnsPolicyConfig`, с read-only учётом GPO-правил), `apps.rs` читает `Uninstall`-ветки реестра напрямую, сброс DNS-кэша выполняется in-process через `dnsapi.dll!DnsFlushResolverCache`;
  - удалён 80 мс опрос `GetAsyncKeyState` в `tray.rs` (паттерн keylogger): закрытие трея работает через `SetForegroundWindow` + `WindowEvent::Focused(false)` + `Escape`;
  - удалено сканирование и запуск `avp.exe`/`avpui.exe` (`conflicts.rs`, `open_antivirus` открывает `windowsdefender://`);
  - в `tauri.conf.json` заполнены метаданные `publisher`, `shortDescription`, `copyright`.
- **Полноценная работа через `MankaHubd` без UAC.** Добавлен `autoselect::CandidateRunner` и команда `start_candidate` (с проверкой кандидата по каталогу на стороне службы): автоподбор, сторож, правила приложений, смена сетевого профиля и обновление списков работают без прав администратора при активной службе. Убран ложный UAC-баннер в GUI. `full_uninstall` очищает оба владельца NRPT (`META_OWNER` и `AI_OWNER`). `tgws_extra` фильтруется по allowlist.
- **Material 3 Soft, модульный трей T1 и Simple Home 2.0.** Обновлены tonal-токены (`--surface-0..3`, контраст Clay AA), настройки объединены с 7 до 5 вкладок (`Основное`, `Обход и сеть`, `Компоненты`, `Обновления`, `Журнал и система`). Трей `TrayPanel.svelte` пересобран по концепту T1 (M3 Quick Tiles) с динамической авто-высотой (`resize_tray_panel`) и модульным наполнением — плитки показываются только для установленных/доступных компонентов. `SimpleHome.svelte` получил «Живой пульс» без фоновой нагрузки (кэшированный статус + точечная проверка сервиса только по клику) и модульную сетку установленных компонентов с прямым переключателем AI Smart DNS.
- **Хотфикс установщика 0.18.1.** Возвращён `bundle.publisher = "manka"` (ключ реестра NSIS `HKLM\SOFTWARE\manka\Manka` совпадает с 0.17.x, поэтому обновление поверх нестандартной папки вроде `C:\Manka` больше не создаёт новую установку в `C:\Program Files\Manka`). В `hooks.nsh` убран `/nonfatal` и добавлен compile-time `!if /FileExists` + `!error`, гарантирующий упаковку `manka-hubd.exe` в NSIS-установщик.

## 39. Аудит ПК и Android, живой failover AI Smart DNS и унификация поведения

- **Живой failover и гистерезис AI Smart DNS (`crates/manka-core/src/ai/`, `src-tauri/src/ai_auto.rs`, `background.rs`).** Добавлен лёгкий мониторинг только активного провайдера (`probe_active_health` + `failover_failed_services`) каждые 2 минуты и мгновенно при смене сети или выходе из сна (`CoreState::ai_network_changed`): при обрыве выбранного провайдера Manka за 1–2 с переключается на проверенный резервный из кэша (или каталога) без ожидания 30-минутного прогона. При плановых проверках действует гистерезис `choose_provider_sticky` (переключение только если соперник быстрее ≥35% и ≥350 мс) и защита от ложного сброса при временном офлайне базового DNS. В запуск `dnsproxy.exe` добавлены `--hosts-file-enabled=false`, `--timeout=4s`, DoH-bootstrap и fallback-резолверы (`8.8.8.8`/`1.1.1.1`).
- **Исправления аудита ПК:**
  - `store::prune_removed`: не проверяет пресеты самого удаляемого набора и не блокируется активной стратегией другого набора;
  - `paths::strategy_kit_dir` + `autoselect::ready_candidates`: полная поддержка стратегий `Source::Zapretgui`;
  - `Ai.svelte`: кнопка «Очистить» теперь действительно сбрасывает выбор, а не включает рекомендуемые;
  - `commands/engine.rs`: применение `tgws_buf_kb` и `meta_horizon_dns` (вызов `hub_client::meta_dns_apply()`) сразу при сохранении;
  - `doctor.rs` + `system.rs` + `Logs.svelte`: учёт активной службы `MankaHubd` в проверке прав, удаление фиктивной строки антивируса, экспорт `hubd.log` / `dns-host.log` / `ai-state.json` и вкладки логов службы/DNS; остановка и удаление службы `MankaHubd` в `full_uninstall`;
  - `whatsapp_media.rs`: расширен список `STATIC_EDGES` до паритета с Android; из `manka-hostlist.txt` убраны 20 дублирующих `*.co.uk` доменов Telegram CF.

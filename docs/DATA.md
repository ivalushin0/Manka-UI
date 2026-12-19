# Форматы данных Manka для Windows

Все файлы — UTF-8 JSON. Записи атомарные: временный файл рядом с целевым, затем
`MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` — крах посреди
записи не оставляет ни обрезанный, ни пропавший файл.
Корень данных — `<папка установки>\data` (по умолчанию `C:\Program Files\Manka\data`;
переопределяется `MANKA_DATA_DIR`). Всё приложение и его данные живут в одной папке.
Повреждённый `settings.json` не затирается молча и не заменяется дефолтами:
он остаётся на месте, копируется рядом как `settings.corrupt-ГГГГММДД-ЧЧММСС.json`,
событие пишется в `logs\app.log`, а GUI показывает баннер восстановления.
Обычные сохранения блокируются, пока пользователь явно не восстановит
последнюю рабочую копию `settings.json.bak` или не сбросит настройки.
Неизменившиеся файлы настроек, списков и JSON не переписываются при старте.

## settings.json

Файл лежит в `<папка установки>\data\user\settings.json` (начиная с 0.10.1).
Эта папка доступна на запись группе «Пользователи», поэтому GUI работает без
UAC; компоненты, `presets.json`, kits и списки остаются в admin-only части
`data\` и проверяются службой перед запуском.

```jsonc
{
  "enabled": true,                    // обход должен быть запущен
  "engine": "zapret2",                // zapret2 | zapret | byedpi
  "active": { "zapret2": "builtin-z2-faketls" },
  "option_value": { "store-...::YTDB_YTQC": 2 },
  "flag_value": { "store-...::useGameFilterTCP": false },
  "fake_sni": "www.google.com",
  "block_quic": true,
  "discord_voice": true,              // UDP voice/STUN profile for Discord
  "meta_pac_enabled": true,           // local PAC for WhatsApp/Instagram
  "meta_pac_whatsapp": true,
  "meta_pac_instagram": true,
  "meta_horizon_dns": true,           // clean DoH NRPT path for Meta Horizon Link; added in 0.14.1, missing => true
  "game_filter_mode": "off",          // off | tcp | udp | all
  "game_filter_tcp": "1024-65535",
  "game_filter_udp": "1024-65535",
  "ipset_enabled": false,             // lists/ipset-all.txt
  "app_rules_enabled": false,
  "app_rules": [{ "path": "C:\\...\\Discord.exe", "name": "Discord.exe", "enabled": true }],
  "autostart": false,
  "start_minimized": true,            // запуск сразу в трей
  "close_to_tray": true,
  "debug_logs": false,
  "settings_version": 1,              // one-time migrations; missing = 0

  "tgws_enabled": false,
  "tgws_port": 1443,
  "tgws_secret": "0123456789abcdef0123456789abcdef",
  "tgws_pool_size": 4,
  "tgws_buf_kb": 256,
  "tgws_cloudflare": true,
  "tgws_dc_ips": "2:149.154.167.220, 4:149.154.167.220",
  "tgws_extra": "",

  // ByeDPI (0.10.1): local SOCKS5 engine. ciadpi binds 127.0.0.1:<port>;
  // apps connect to socks5h://127.0.0.1:<port>, and probes use it automatically.
  "byedpi_port": 1080,

  // WARP include-mode split (0.9.0). managed_* is owned by Manka and removed
  // when the feature is disabled; user-added WARP rules are never stored here.
  "warp_split_enabled": false,
  "warp_split_services": ["x", "discord_voice"],
  "warp_split_custom_hosts": ["example.com"],
  "warp_split_managed_hosts": ["x.com", "discord.media"], // entries Manka may remove
  "warp_split_managed_ips": ["104.29.136.184"],
  "warp_split_voice_ips": ["104.29.136.184"],

  // Только миграция legacy-состояния системы (0.16.0 удалила управление
  // системным DNS/DoH, hosts и IPv6). Если старая версия успела применить
  // dns_backup или режим IPv6, апгрейд/служба/uninstall восстанавливают
  // исходный резолвер и DisabledComponents, после чего backup очищается.
  // Новые установки эти поля не заполняют; dns_provider, dns_custom_*,
  // dns_local_* и ipv6_mode=default больше не используются.
  "dns_backup": null,
  "ipv6_mode": "default",
  "ipv6_backup": null,

  "targets": ["youtube", "discord", "general", "instagram", "facebook", "tiktok", "cdn"],
  "custom_targets": "example.com",
  "custom_services": [
    {
      "id": "site-mabc123",
      "name": "Example",
      "url": "https://example.com/",
      "targets": ["https://example.com/", "https://example.com/app.js"],
      "domains": ["example.com"],
      "created_at": 1796470000000
    }
  ],
  "autoselect_full": false,
  "autoselect_include_store": true,
  "autoselect_requests": 2,
  "autoselect_timeout": 8,
  "autoselect_stop_after_perfect": 2,
  "autoselect_targets": ["youtube", "discord", "general", "instagram", "facebook", "tiktok", "cdn"], // legacy mirror of targets

  "last_check": 0,
  "last_check_rate": -1,

  "update_interval_hours": 6,         // как часто проверять обновления компонентов
  "last_update_check": 0,
  "update_repo": "ivalushin0/Manka-UI", // репозиторий самообновления (owner/repo)
  "auto_update_check": true,
  "app_update_interval_hours": 24,
  "last_app_update_check": 0,

  "watchdog_enabled": true,           // сторож: перепроверка стратегии в фоне
  "watchdog_interval_min": 15,        // период проверки, минут
  "last_watchdog_check": 0,

  "lists_auto_update": false,         // автообновление внешних списков доменов
  "lists_update_interval_hours": 24,
  "lists_sources": [],                // свои URL (https) дополнительных списков
  "last_lists_update": 0,

  "language": "ru",
  "theme": "dark"                    // dark = Aurora, light = Clay
}
```

## presets.json

Массив пользовательских и автоматически выбранных стратегий:

```jsonc
[
  {
    "id": "auto-zapret2-1a2b3c4d5e6f7788",  // id включает движок: один шаблон может быть и для zapret, и для zapret2
    "engine": "zapret2",
    "name": "Zapret2 · FAKE TLS AUTO",
    "source": "auto",                 // builtin | store | user | auto | catalog
    "template": "--wf-tcp-out=80,443 --lua-desync=...",
    "description": "найдено автоподбором",
    "kit_id": null,
    "variables": {},
    "options": [
      { "variable": "YTDB_YTQC", "title": "QUIC", "default_value": "", "values": ["..."] }
    ],
    "flags": [
      { "key": "useGameFilterTCP", "title": "Игровой фильтр TCP", "default": false }
    ],
    "tcp_ports": "80,443",
    "udp_ports": "443",
    "game_filter": false,
    "tags": ["youtube", "discord"],
    "score": 100,
    "created_at": 1795269154469
  }
]
```

`template` может содержать:

- `%NAME%` — переменные набора (`variables`, `commaVars`);
- `$GETCURRENTDIR()`, `%~dp0` — папка набора;
- `$KIT`, `$ENGINE`, `$LUA`, `$FAKE`, `$LISTS`, `$EXCLUDE`;
- `{sni}` — `settings.fake_sni`;
- `$LOCALCONDITION(flag==true ? ... : ...)`;
- `$EMPTY` — пустая строка.

## lists/store/<store_id>.txt

Domain lists installed from the CDPI store. `rebuild_effective` merges them
into `lists/effective-hostlist.txt`; the engine never reads the store file
directly. `lists/<store_id>.txt` is the pre-0.5.1 location and is still read
for migration/removal, but new installs write into `lists/store/`.

## hosts.txt

`data/user/hosts.txt` (0.10.1; migrated from the old root copy) is served only by
the local DNS resolver. Format: `IP domain [alias...]` per line, `#` comments;
the service re-reads it every two seconds.

## components/<id>/current.json и component.json

```json
{
  "version": "6b4375fa04f6",
  "dir": "6b4375fa04f6",
  "installed_at": 1795269154469,
  "previous": "a1b2c3d4e5f6"
}
```

`components/<id>/component.json` is a verified copy of the signed built-in
manifest (id, provider, versioning, install target/preserve, run/health/update
and Ed25519 signature). The binary always verifies the embedded copy; the file
is informational for admins/Doctor.

## zapretgui/

Admin-only cache written by `zapretgui_import`:

- `zapretgui/strategies.json` — imported `Strategy[]` with `source: "zapretgui"`
  and templates referencing `$KIT/...`;
- `zapretgui/assets/{bin,lists,lua,windivert.filter}/` — resolved referenced
  assets (including recorded fallbacks);
- `zapretgui/report.json` — commit, imported/skipped counts, missing and
  fallback references, asset download errors.

## kits/<store_id>/manka-kit.json

```json
{
  "name": "YtDisBystro",
  "version": "3.4",
  "store_id": "CSYOKS001",
  "source": "https://github.com/Storik4pro/YtDisBystro",
  "installed_at": 1795269154469
}
```

## results/history.json

Массив последних 30 прогонов:

```jsonc
[
  {
    "id": "1795269154469",
    "time": 1795269154469,
    "engine": "zapret2",
    "targets": ["https://www.youtube.com/", "https://discord.com/"],
    "baseline_ok": 0,
    "baseline_total": 4,
    "tested": 21,
    "results": [
      {
        "name": "Zapret2 · FAKE TLS AUTO",
        "template": "...",
        "strategy_id": "builtin-z2-faketls",
        "engine": "zapret2",
        "percent": 100,
        "ok": 4,
        "total": 4,
        "avg_ms": 706,
        "sites": [
          { "url": "https://www.youtube.com/", "ok": 2, "total": 2,
            "avg_ms": 640, "status": 200, "bytes": 65536, "error": null }
        ]
      }
    ]
  }
]
```

## logs

- `logs/app.log` — действия UI и автозапуск (0.10.1: `data/logs/`);
- `logs/engine.log` — командная строка движка (winws/winws2/ciadpi), PID, код
  выхода, stderr/stdout;
- `logs/tgws.log` — то же для прокси;
- `logs/hubd.log` — служба `MankaHubd`;
- `logs/dns-host.log` — общий loopback-резолвер AI Smart DNS и Meta Horizon DNS
  (старт/остановка/ошибки NRPT и backoff без пользовательских данных);
- `logs/dns-host-process.log` — stdout/stderr общего `dnsproxy.exe`.

Логи действий при превышении 4 МБ ротируются: предыдущий файл сохраняется
рядом как `<имя>.old`, вместо безвозвратного стирания содержимого. Процессные
логи (`engine.log` и т.п.) по-прежнему ограничиваются хвостом.

## network_profiles

```json
"network_key": "ethernet|192.168.1.1|aa-bb-cc-dd-ee-ff",
"network_profiles": {
  "ethernet|192.168.1.1|aa-bb-cc-dd-ee-ff": {
    "label": "Ethernet (192.168.1.1)",
    "engine": "zapret2",
    "strategy_id": "auto-zapret2-...",
    "strategy_name": "fake blob fake_default_tls ...",
    "percent": 91,
    "updated_at": 1796202490446
  }
}
```

`network_key` пишется при каждом запуске. Профили не синхронизируются между
компьютерами: у одного и того же провайдера на разных машинах может быть
разный шлюз. Секретов в профиле нет.

## service_profiles

```json
"service_profiles": {
  "discord": {
    "strategy_id": "user-composite-78289662af92a4b9",
    "strategy_name": "Композит · Discord",
    "percent": 100,
    "updated_at": 1796471654666
  },
  "custom:site-mabc123": {
    "strategy_id": "user-composite-...",
    "strategy_name": "Композит · Example",
    "percent": 87,
    "updated_at": 1796472000000
  }
}
```

Ключ — id вкладки сервиса: группа целей (`discord`, `youtube`, `general`) или
`custom:<id>` из `custom_services`. Значение — композитная стратегия, которую
вкладка «Сервисы» показывает справа. Запись создаётся командой
`compose_service_strategy`; `strategy_id` ссылается на пользовательскую
стратегию в `presets.json`.

С 0.15.0 в этом же map могут храниться отдельные профили приложений. Ключ
`app:<catalogue-id>` используется для приложений, которым нужен собственный
домен-профиль (например, `app:steam`); приложение, чьи домены совпадают с
существующей группой сервисов, использует общий ключ группы (`discord`).
Приложение не получает отдельный файл настроек и не влияет на остальные
ключи. Замена общей стратегии или глобальный автоподбор очищают записи
`service_profiles`, потому что новый композит их больше не содержит.

## Каталог установленных приложений (0.15.0)

Сканирование запускается вручную или при первом открытии вкладки
«Подбор и стратегии → Приложения». Оно не создаёт файлов: результат живёт в
памяти GUI до повторного сканирования. MankaHubd его не хранит.

- Источник — только метаданные uninstall-ключей Windows (`DisplayName`,
  `Publisher`, `DisplayVersion`, `InstallLocation`, `DisplayIcon`,
  `SystemComponent`, `ParentKeyName`, `ReleaseType`) для машины и текущего
  пользователя. Чтение идёт через скрытый фиксированный PowerShell-скрипт,
  без запуска установленных программ и без передачи инвентаря в сеть.
- В пользовательский список не попадают системные компоненты, обновления,
  runtime/redistributable, драйверы и служебные компоненты вендоров; дубли
  имени и издателя схлопываются. Это эвристика отображения, а не удаление
  чего-либо из системы.
- Сетевой профиль сопоставляется по консервативному встроенному каталогу
  `crates/manka-core/src/apps.rs` (имя/издатель/имя exe). Для известных
  приложений возвращаются только публичные проверочные адреса и домены.
  Неизвестные программы остаются в блоке «Остальные установленные программы»
  с `kind=unknown`; Manka не утверждает, что они заблокированы, и не создаёт
  им профиль.
- Значения `kind`: `dpi` — можно запустить точечный автоподбор и сохранить
  `app:<id>`-профиль; `browser` — трафик зависит от сайтов и обслуживается
  общим обходом/вкладкой «Сервисы»; `meta` — локальный DNS/PAC Meta;
  `telegram` — MTProto-прокси; `ai` — AI Smart DNS; `unknown` — профиля нет.
- `profile_key` совпадает с ключом `service_profiles` для будущего
  `compose_service_strategy`; `profile_id` — стабильный id каталога,
  `profile_title` — его каноническое название. `targets` — публичные URL для
  команды `probe_targets`, `domains` — суффиксы для будущего композита.

## AI Smart DNS (0.11.0)

В `settings.json` добавлены поля (старые файлы без них читаются с безопасными значениями по умолчанию):

- `ai_enabled` (`false`) — запрошен ли Smart DNS;
- `ai_services` — выбранные id сервисов, по умолчанию `chatgpt`, `gemini`, `claude`;
- `ai_overrides` — map `service_id -> provider_id` для ручных закреплений;
- `ai_auto_check` (`true`) — периодическая автопроверка/автолечение;
- `ai_state` — зеркало последнего отчёта (каноническая копия ниже);
- `ai_custom_name`, `ai_custom_doh` — свой DoH (только https, проверяется);
- `ai_catalog_services`, `ai_catalog_providers`, `ai_catalog_updated` — последние валидированные raw-копии удалённых каталогов и время обновления.

Служебные файлы AI (не секреты, но производное состояние):

- `data/user/ai/state.json` — канонический отчёт проверки. Его пишет GUI, а MankaHubd обновляет при фоновой автопроверке с закрытым GUI; GUI переносит более свежий отчёт в `settings.ai_state`.
- `data/user/ai/nrpt-owned.json` — снимок принадлежащих Manka AI NRPT-правил (GUID, display name, comment, namespaces, name servers) для отката и идемпотентной синхронизации.
- `data/user/meta/nrpt-owned.json` — отдельный снимок правила `Manka Meta DNS`.
- `data/components/aidns/v0.87.1/dnsproxy.exe`, `LICENSE`, `NOTICE.txt` — извлечённый и проверенный по SHA256 официальный AdGuard dnsproxy из встроенного архива `crates/manka-core/assets/aidns/dnsproxy-windows-amd64-v0.87.1.zip`.
- `data/logs/dns-host.log` — события общего резолвера; `data/logs/dns-host-process.log` — stdout/stderr dnsproxy.
- Начиная с 0.13.0 отчёт `state.json` и зеркало `settings.ai_state` содержат `checkVersion` (`check_version` в Rust, текущая версия 5; встроенные каталоги services v2 / providers v4). Снимки без этого поля или с другой версией считаются устаревшими: они не используются для выбора провайдера/правил, а `dns_supervise` при включённой автопроверке запускает новую проверку. Кэш удалённых каталогов AI применяется только при версии не ниже встроенной (сейчас services v2, providers v4).

Глобальные поля `dns_backup`, `ipv6_*`, `warp_split_*` к AI-режиму не относятся и AI-командами не изменяются. В 0.16.0 legacy-поля `dns_provider`, `dns_custom_*`, `dns_local_*` удалены из схемы; `dns_backup` и `ipv6_*` сохранены только для восстановления состояния, применённого старыми версиями.

## AI Smart DNS и Meta Horizon DNS (общий резолвер с 0.16.0)

Оба режима используют один проверенный AdGuard `dnsproxy.exe` только на `127.61.0.1:53` с публичными DoH `1.1.1.1`/`8.8.8.8`. Глобальный DNS адаптера, hosts, IPv6 и чужие NRPT-правила не изменяются; `dnsproxy` запускается скрыто, его stdout/stderr пишется в `data/logs/dns-host-process.log`. NRPT-владение остаётся раздельным: AI использует `DisplayName`/comment «Manka AI Smart DNS» и `user/ai/nrpt-owned.json`, Meta — `DisplayName` «Manka Meta DNS», comment-префикс «Manka Meta DNS;» и `user/meta/nrpt-owned.json`. У каждого владельца собственные namespaces, поэтому отключение AI снимает только AI-правило и оставляет Meta, а отключение Meta — наоборот. При падении/ошибке старта снимаются только принадлежащие Manka правила; backoff 30→60→120→240→480 с. При смене сети процесс перезапускается для сброса GeoDNS-кэша; после старта/снятия правил и смены конфигурации вызывается `flush_dns_cache`.

`meta_horizon_dns` (bool, по умолчанию `true`; отсутствие поля в старом `settings.json` означает `true`) направляет через собственное NRPT-правило корни `oculus.com`, `oculuscdn.com`, `meta.com`, `facebook.com`, `facebook.net`, `fbcdn.net`, `fbsbx.com`. Провайдер отдаёт для `graph.oculus.com`, `www.facebook.com`, `edge-mqtt.facebook.com` и CDN-имён пустой/CNAME-only ответ, хотя публичные anycast-площадки Meta доступны по TCP/TLS; нативный Oculus Runtime использует системный `getaddrinfo`, поэтому PAC-прокси его не спасает. Настройка не зависит от `enabled`, `ai_enabled` и `meta_pac_enabled`: выключение обхода или AI не ломает разрешение Meta. Пересекающийся чужой NRPT namespace пропускается с предупреждением в логе; если заняты все корни единственного активного режима, процесс останавливается и правило Manka не создаётся.

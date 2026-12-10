# Списки обхода

Manka использует два текстовых списка в `<папка установки>\data\lists`
(по умолчанию `C:\Program Files\Manka\data\lists`):

## `manka-hostlist.txt` — что требует обхода

Домены, к которым применяется DPI-десинхронизация. Всё, чего нет в этом списке,
не трогается вовсе. Список собран и объединён из:

- `Flowseal/zapret-discord-youtube` — `lists/list-general.txt`, `lists/list-google.txt`
  (Discord, YouTube, Google, Cloudflare/DNS, медиа-сервисы);
- популярных российских наборов для zapret/GoodbyeDPI (Instagram, Facebook, X/Twitter,
  TikTok, Telegram Web, LinkedIn, Reddit, Spotify, Netflix, заблокированные медиа и
  торрент-трекеры);
- `CDPIUI-Store` и подписок CDPI, установленных в Manka.

Указывать базовый домен достаточно: zapret автоматически покрывает поддомены.
Строка, начинающаяся с `^`, означает только точный хост без поддоменов.

## `manka-exclude.txt` — что не требует обхода

Домены, которые исключены из десинхронизации. Сюда входят:

- российские банки, госуслуги, Yandex, VK, Mail.ru, Ozon, Wildberries, Avito, RZD,
  Кинопоиск и другие сервисы, которые работают без обхода и ломаются от подмены TLS;
- Microsoft, Steam, Epic Games, Riot, NVIDIA, Twitch и другие сервисы, которым
  обход не нужен;
- AI-сервисы: Kimi/Moonshot, Qwen/Tongyi, DeepSeek, ChatGPT/OpenAI, Claude, Gemini,
  Mistral, Hugging Face, Groq, OpenRouter, Perplexity, Character.ai, Midjourney,
  ElevenLabs, Suno и другие — их TLS не должен изменяться;
- AnyDesk, Radmin, Tailscale, TeamViewer, RustDesk и другие средства удалённого доступа;
- CDN-домены AI-сервисов (`volces.com`, `alicdn.com`, `aliyuncs.com` и т.п.).

`hostlist-exclude` имеет приоритет над `hostlist`: если домен попал в оба списка,
десинхронизация к нему не применяется.

`accounts.youtube.com` намеренно **не** входит в exclude: именно через него
завершается вход в Google-аккаунт на YouTube, а провайдер режет этот хост. Он
покрывается строкой `youtube.com` в hostlist, поэтому вход работает, когда
включён обход. Исключать его нельзя — страница входа будет висеть.

## `tgws-cf-domains.txt` — домены Telegram-прокси

Управляемый файл: Cloudflare-домены, которые использует `tg-ws-proxy-rs`
(`kws2.*`). Их TLS тоже фильтруется провайдером, поэтому они автоматически
добавляются в итоговый hostlist. Manka обновляет список из upstream прокси
(замаскированные домены деобфусцируются) и **заменяет его целиком**: домены,
которые исчезли из upstream, удаляются, а не копятся годами — иначе прокси
тратил бы таймауты на мёртвые хосты. Пользователю редактировать этот файл
не нужно.

## `effective-hostlist.txt` — итоговый список для движка

Объединение `manka-hostlist.txt`, скачанных списков и `tgws-cf-domains.txt`.
Именно его получает winws (`--hostlist=`). Строки `^` сохраняются (точный хост).
В режиме «по списку» пустой итоговый список — ошибка запуска движка с явным
сообщением (а не молчаливый десинк всего трафика, как было раньше).

## QUIC

При включённой настройке «Блокировать QUIC» исходящий QUIC Initial на UDP/443
отбрасывается **только для доменов из hostlist** — браузер переходит на TCP, где
и применяется десинхронизация. Остальные сайты (Google-авторизация, обычные
HTTPS-ресурсы) продолжают использовать QUIC и не зависают. При режиме
`bypass_scope = all` QUIC отбрасывается для всего трафика, кроме exclude-списка.

## Проверка списков и медиа

Наличие домена в hostlist ещё не значит, что медиа работает: провайдер может
резать конкретный CDN по IP. Поэтому проверки Manka делят сайт и медиа:

- YouTube: статические `youtube.com`, превью, `redirector` и API **плюс**
  реальные `rr*.googlevideo.com` (`/generate_204`, строго 204). Хосты
  извлекаются из watch-страницы и кэшируются на час.
- Instagram: `static.cdninstagram.com` проверяется настоящими WebP-файлами.
  HTML/API идёт через PAC, а `scontent*.cdninstagram.com` / `fbcdn.net` — только
  напрямую через стратегию: подписанный URL конкретного CDN-узла нельзя
  проводить через общий Meta-edge (это даёт 404/ERR_FAILED).
- Если стратегия открывает страницу, но видео/фото не грузится, автоподбор
  больше не должен ставить ей 100%.

## Сверка с белым списком и чужими наборами

Проверка 05.12.2026:

- **Белый список Минцифры/РКН** (сервисы, которые должны работать при
  ограничениях мобильного интернета). Крупные домены из него уже в
  `manka-exclude.txt` (`yandex.ru`, `ya.ru`, `yandex.net`, `yastatic.net`,
  `vk.com`, `vk.ru`, `userapi.com`, `mail.ru`, `ozon.ru`, `wildberries.ru`,
  `avito.ru`, `gosuslugi.ru`, `gov.ru`, `sberbank.ru`, `alfabank.ru`,
  `gazprombank.ru`, `tbank.ru`, `rzd.ru`). Остальные (Rutube, 2GIS, HH, Tutu,
  Gismeteo, Dodo и т.п.) вообще не входят в hostlist, то есть идут напрямую.
  Ни один проверенный white-list-домен не попадает под десинк.
- **Flowseal `list-general.txt`/`list-google.txt`**: hostlist покрывает все
  записи, кроме `zendesk.com` (у нас есть, у Flowseal нет) и
  `fonts.googleapis.com`/`www.gstatic.com`/`google.ru` — они отвечают напрямую
  (404/404/200) и обход им не нужен.
- **YtDisBystro**: добавили `discordapp.io` (был в Discord-списке, у нас
  отсутствовал). `yt.be`, `gvt1.com`, `ggpht.com` проверены: `yt.be` и
  `redirector.gvt1.com` отвечают напрямую, `ggpht.com` не резолвится в apex,
  а `yt3/yt4.ggpht.com` уже в hostlist.
- **Пересечение групп**: Instagram и Facebook убраны из «Общих сайтов», чтобы
  один хост не попадал в два профиля. «Общие сайты» — только X, LinkedIn,
  Rutracker, Proton, OpenDesign.

## Проверка всего списка

«Настройки → Обход → Списки доменов» показывает:
- сколько доменов в `effective-hostlist.txt` и в `manka-exclude.txt`;
- режим обхода (`только список` / `весь трафик`);
- кнопки быстрой (500 доменов) и полной проверки, прогресс и отмену.

Полная проверка идёт по всему `effective-hostlist.txt` с конкурентностью 64.
Для скорости проверяются TLS и HTTP-заголовки, без чтения тела: иначе один
сервер, отдавший заголовки и зависший на теле, останавливал бы весь прогон.
Глубокие проверки видео/фото остаются в автоподборе, где целей немного.

Ошибки классифицируются:
- `dns` — домен больше не резолвится; такие записи по умолчанию скрыты, потому
  что это чаще всего мёртвые сайты, а не проблема обхода;
- `timeout`, `tls`, `connect`, `network` — реальные проблемы, их можно добавить
  в «Сервисы» кнопкой «В сервисы» и подобрать отдельную стратегию.

Отчёт сохраняется в `results/hostlist-check.json`; проверка не меняет списки,
стратегии или настройки.

## Источники

- https://github.com/Flowseal/zapret-discord-youtube
- https://github.com/bol-van/zapret
- https://github.com/Storik4pro/CDPIUI-Store
- https://github.com/ValdikSS/GoodbyeDPI

## Re:filter и Re:filter – Ip — в чём разница

- **Re:filter** (`domains_all.lst`) — список **доменов**, которые блокирует провайдер.
  Именно он используется как `--hostlist`, и Manka скачивает его автоматически при
  обновлении списков (встроенный источник + зеркало jsDelivr). Отдельно устанавливать
  его из магазина CDPI не нужно — это тот же файл.
- **Re:filter – Ip** — список **IP-подсетей** в формате ipset. Он нужен движку только при
  работе через `--ipset` (когда провайдер блокирует по IP, а не по SNI). Manka `--ipset`
  не использует, поэтому этот список не скачивается и не нужен: он ничего не меняет.
  С 0.5.1 IP-подписки (`isubscription`) и hosts-подписки (`hsubscription`) не показываются
  в каталоге компонентов: кнопка «Установить» для них всё равно возвращала ошибку
  «тип не поддерживается». Доменные списки (`lsubscription`) устанавливаются в
  `data/lists/store/` и реально попадают в `effective-hostlist.txt`.

Списки можно редактировать вручную; zapret перечитывает их при изменении.

Начиная с 0.5.2 Manka читает метаданные релизов с публичной страницы GitHub, а не
через REST API: лимит 60 запросов в час больше не приводит к `HTTP 403 Forbidden`
при установке наборов и списков. SHA256 по-прежнему берётся со страницы релиза и
проверяется перед распаковкой.

## Обновление встроенных списков

Встроенные `manka-hostlist.txt` и `manka-exclude.txt` дополняются при запуске:
недостающие записи из assets дописываются в пользовательские файлы, а
устаревшие (например, `accounts.youtube.com` в exclude) удаляются. Это нужно,
чтобы исправления вроде «вход в YouTube снова работает» доходили до уже
установленных копий, а не только до новых. Пользовательские строки и
комментарии сохраняются; встроенные записи не удаляются.
## Service coverage and probe targets (0.7.3)

`bypass_scope = list` is the default, and it means exactly what it says: only hosts
from `effective-hostlist.txt` reach the DPI profiles. The built-in list is one union
source; it now also contains the service domains the apps use beyond their probe URLs
(Meta CDNs, TikTok CDNs) and the three Cloudflare probe targets used by the `cdn`
group. Without the probe targets the autoselect measured hosts that were never
processed, so a perfect score said nothing about the strategy.
`challenges.cloudflare.com` is protected by `manka-exclude.txt`; a bare
`cloudflare.com` entry would overlap it, hence `www.cloudflare.com`.

Discord's service group also includes `discord.media` (see `group_domains`), because the
voice control socket is `c-arnNN.discord.media` on ports 2053/2083/2087/2096/8443. The
composite split applies the measured 443 TLS pipeline to those ports; a hostlist without
`discord.media` would leave the RTC socket unmatched even though `discord.com` is listed.
The UDP media server is an IP address, so it cannot be covered by a hostlist; it is
handled by the port-based voice profile (`19294-19344`, `50000-50100`).

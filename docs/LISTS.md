# Списки обхода

Manka использует два текстовых списка в `%LOCALAPPDATA%\MankaData\lists`:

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

## Источники

- https://github.com/Flowseal/zapret-discord-youtube
- https://github.com/bol-van/zapret
- https://github.com/Storik4pro/CDPIUI-Store
- https://github.com/ValdikSS/GoodbyeDPI

Списки можно редактировать вручную; zapret перечитывает их при изменении.

## Обновление встроенных списков

Встроенные `manka-hostlist.txt` и `manka-exclude.txt` дополняются при запуске:
недостающие записи из assets дописываются в пользовательские файлы, а
устаревшие (например, `accounts.youtube.com` в exclude) удаляются. Это нужно,
чтобы исправления вроде «вход в YouTube снова работает» доходили до уже
установленных копий, а не только до новых. Пользовательские строки и
комментарии сохраняются; встроенные записи не удаляются.
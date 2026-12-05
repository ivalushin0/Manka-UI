# Manka · Material 3 Expressive concepts

Три HTML-макета главного экрана Manka. Открой `index.html` и выбери
направление. Все файлы автономны: HTML + CSS + небольшой JS для переключения
«Простой / Расширенный» и тумблеров.

## Что взято из M3 Expressive

Источники: официальные страницы Material Design 3 —
[Start building with Material 3 Expressive](https://m3.material.io/blog/building-with-m3-expressive),
[Color](https://m3.material.io/styles/color/overview),
[Typography](https://m3.material.io/styles/typography/overview),
[Shape](https://m3.material.io/styles/shape/overview),
[Motion physics](https://m3.material.io/styles/motion/overview/how-it-works),
[Cards](https://m3.material.io/components/cards/overview),
[Navigation rail](https://m3.material.io/components/navigation-rail/overview),
[App bars](https://m3.material.io/components/app-bars/overview).

Правила, которые использованы:

- **Emphasized typography.** Roboto Flex, крупные display/headline-стили с
  плотным трекингом, отдельные выразительные акценты. Не вся типографика
  «жирная»: иерархия строится на размере, весе и цвете.
- **Выразительность без «лепестков».** Карточки и плитки — обычные скруглённые
  прямоугольники с крупным радиусом; характер задают цвет, масштаб, orb,
  pill-кнопки и движение, а не асимметричные углы.
- **Rich and nuanced color.** Тональные поверхности + primary/secondary/tertiary
  роли, а не один акцент. Контраст текста проверен визуально.
- **Contain content.** Логические группы: hero, карточки компонентов, метрики,
  нижние действия.
- **Motion springs.** CSS-переходы с лёгким overshoot (`cubic-bezier(.2,1.35,.35,1)`),
  hover-подъём карточек, «дыхание» hero-объекта. Есть `prefers-reduced-motion`.
- **Component flexibility.** Rail можно свернуть в простом режиме, карточки
  перестраиваются, панели меняют форму, а не только цвет.
- **Один hero-момент на экран.** В Aurora — светящийся orb; в Clay — органическая
  форма статуса; в Signal — живой индикатор и кольцо оценки.
- **Навигация.** Expanded/collapsed navigation rail с pill-индикатором активного
  пункта; top app bar с режимом и статусом; window controls остаются частью
  шапки, как в текущей Manka.

## Варианты

| Вариант | Характер | Когда выбирать |
|---|---|---|
| **A · Aurora** | Выразительный, тёмный, «магия» | Если Manka должна выглядеть как флагманский продукт и hero-момент важен |
| **B · Clay** | Светлый, тёплый, редакционный | Если важнее доверие, спокойствие и читаемость для нетехнических людей |
| **C · Signal** | Плотный, технический, «приборная панель» | Если важнее цифры, монитор и быстрый доступ к состоянию |

## Что учтено после просмотра реальных Google-приложений

На подключённом Pixel/Xiaomi открыты Google Photos, Gmail, Drive, Calendar и
Keep. В реальных приложениях, в отличие от некоторых примеров на сайте M3:

- карточки и плитки — **обычные скруглённые прямоугольники**, без «лепестков»;
- нижняя навигация — **floating dock**: активный пункт получает pill с иконкой
  и текстом, неактивные — только текст; справа отдельная FAB;
- один акцентный цвет (лавандовый/голубой) на почти-чёрном фоне;
- крупные поисковые pill в верхней части, списки в отдельных контейнерах;
- много воздуха, но плотные группы контента.

Поэтому Aurora 2.0 получила ровные радиусы, нижний dock и метрики из Signal;
Telegram стал тонкой плашкой, а не большой карточкой; Clay — ровные плитки;
Signal — голубой акцент вместо лайма.

## Android 18 Beta 1: что действительно важно

Android 18 — API 38, первая бета вышла 4 декабря 2026, стабильная платформа
ожидается в феврале 2027. Основные изменения беты:

- мягкие лимиты памяти для фоновых служб (cgroup v2 `memory.high`, вытеснение
  страниц и zRAM вместо немедленного убийства процесса);
- новые возможности Photo Picker, включая встроенную плитку камеры;
- новые system I/O API, lock-free `MessageQueue`, обновления ART;
- улучшения многооконного режима и адаптивных форм-факторов;
- пользовательские штрихи: lock screen shortcuts, numbered notification badges,
  отдельный экран Private DNS;
- графика: mesh-градиенты и progressive blur (анонсированы для Android 18,
  Compose 1.13).

Для десктопной Manka полезны только три последних пункта: адаптивные окна,
mesh-градиенты и progressive blur. Лимиты памяти, Photo Picker и lock screen
shortcuts — мобильные истории, в приложении они не нужны. Aurora использует
слоистые radial-gradient как mesh-подобный фон, `backdrop-filter` для dock и
два брейкпоинта: 1180×800 и 780×520.

## Ограничения макетов

- Это статические HTML-концепты, не финальная интеграция в Svelte.
- Aurora 2.0 уже проверена в 1180×800 и 780×520; Clay и Signal пока
  масштабируются как обычные страницы.

## Что перенесено в Svelte

- Токены Aurora/Clay лежат в `app/src/app.css`, тема хранится в
  `settings.theme` и применяется до первой отрисовки (`main.ts` + `theme.ts`).
- `SimpleHome.svelte` повторяет Aurora: hero с orb, карточка стратегии с
  метриками, Zapret/WARP, тонкая плашка Telegram.
- Нижний dock и переключатель темы — в `App.svelte`; tray, Monitor, Settings,
  модальные окна и журналы переведены на те же токены.
- Проверки медиа (YouTube `rr*.googlevideo.com`, Instagram `scontent`) описаны
  в `docs/DESKTOP.md` и `docs/LISTS.md`: это уже не только HTML-страницы.
- HTML-файлы в этой папке остаются концептами для сравнения, а не кодом
  приложения.
- M3 Expressive для Web официально ещё не выпущен как готовые компоненты,
  поэтому токены и поведение воспроизведены CSS/JS вручную.
- Иконки — встроенный SVG-спрайт, чтобы макеты открывались без интернета
  (кроме шрифта Roboto Flex из Google Fonts; есть системный fallback).

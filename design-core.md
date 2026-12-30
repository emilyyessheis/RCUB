# RCUB / MCUB-fork — точный дизайн core-модулей

Источники (только чтение, код не запускался):

- `original/core/modules/tester.py` — `tester` v1.0.0, author `@hairpin00`
- `original/core/modules/man.py` — `man` v1.1.2, author `@hairpin00`
- `original/core/modules/MCUB_info.py` — `MCUB_info` v1.0.0, author `@hairpin01`
- `original/core/modules/settings.py` — `settings` v1.0.5, author `@hairpin00`
- `original/core/modules/installation.py` — `installation` v1.2.1, author `@rich_beluga && @hairpin00`
- `original/core/modules/translations.py` — `translations` v1.1.0, author `@hairpin00`
- `original/core/modules/tr.py` — `tr` v1.0.3, author `@hairpin00`
- `original/core/modules/switch_inline.py` — `switch_inline` v1.0.0, author `@Hairpin00`

Тексты `self.strings(...)` в самих модулях отсутствуют (`strings = {"name": ...}`) — они живут в langpack'ах `original/core/langpacks/{ru,en,uk,linux,rofl}.yaml`. Ниже RU-тексты выписаны из `ru.yaml` дословно, EN — где важно. ⚠️ В RU-строках массово смешаны кириллица и латинские омоглифы (`пpoвepить`, `Moдyль`, `Вepcия`) — это в оригинале так, при портировании сохранять или чистить осознанно, не случайно.

## 0. Общие принципы дизайна

1. **Parse mode везде HTML** (`parse_mode="html"`), rich-формы — там, где есть кнопки/баннеры (`subinline.rich_form`, `edit_rich`).
2. **Премиум-эмодзи** — только `<tg-emoji emoji-id="...">fallback</tg-emoji>`. Fallback-символ часто не совпадает со смыслом (см. quirks). Для аккаунтов без Premium в guest-`man` делается `downgrade_tg_emoji` → `tg://emoji`-ссылки.
3. **Сначала одно эмодзи, потом результат**: `ping`, `info`, `mcubinfo`, `installation` сначала редактируют сообщение в одно премиум-эмодзи («загрузка»), затем в финальный текст. Это фирменный приём.
4. **Blockquote-блоки**: информация группируется в `<blockquote>` (обычная) и `<blockquote expandable>` (длинное/вторичное). В rich-`man` вместо expandable — `<details><summary>…</summary>…</details>` (в коде есть комментарий-напоминание об этом правиле).
5. **Семантические стили кнопок**: `style="primary"` — обычное действие/навигация, `style="success"` — подтвердить/отправить/выбрать, `style="danger"` — закрыть/отмена/опасное. В rich-тексте те же стили у `<tg-pill style='success|danger'>` и rich-кнопок.
6. **Wordmark MCUB** (повторяется в tester/man/info/settings/installation): если у владельца Premium — 4 премиум-эмодзи подряд, складывающиеся в логотип: первая — персональная эмодзи владельца из `config.USER_EMOJI` (fallback id `5470015630302287916`, fallback-символ `🕳`, у «своих» id — `Ⓜ️`), далее три фиксированные:
   - `5469945764069280010`
   - `5469943045354984820`
   - `5469879466954098867`
   
   Fallback-символы у них плавают: в tester/MCUB_info — `🔮🔮🔮`, в installation — `Ⓜ️Ⓜ️Ⓜ️`. Без Premium вместо wordmark'а текст: в tester — `MCUB`, в MCUB_info/settings/installation — `Mitrich UserBot`.
   Персональные id (захардкожены в MCUB_info/settings, в installation берутся из `config.USER_EMOJI`): `6020965582→5469888215802482605`, `2037125547→5467932472379480411`, `779572293→5470163024989952512`, `8405520863→5470170528297817805`, `855890735→5470063433288290290`.
7. **Баннеры** — см. таблицу в §1. По умолчанию почти везде пусто/выключено, единственный захардкоженный баннер — в `settings .mcub`.
8. **Кастомный текст с плейсхолдерами** есть у `ping` и `info` (Heroku/Hikka-совместимые плейсхолдеры, `strict=False`).
9. Префикс в текстах никогда не хардкодится как `.` в логике, но в langpack-строках usage-примеры местами с точкой (`.manhide`, `.api_mode`), местами с `{prefix}`.

## 1. Баннеры (все)

| Где | Конфиг | Default | Механика |
|---|---|---|---|
| `ping` старт | `start_banner_url` | `""` | Первое edit-сообщение = только start-emoji + баннер. `quote_media=True` → `InputMediaWebPage(url, optional=True)` (превью-цитата), иначе `file=url` (медиа). `invert_media` пробрасывается. |
| `ping` финал | `banner_url` | `""` | То же для финального текста. Если `quote_media` и URL http(s) — webpage-превью; иначе попытка `file=banner_url`, при ошибке — невидимая ссылка: в начало текста добавляется `\u2060` (word joiner) с `MessageEntityTextUrl(offset=0, length=1, url=banner_url)`, все entity сдвигаются на +1. |
| `info` | `info_banner_url` | `""` | URL http(s) или локальный файл. Если задан, но файла нет — fallback на `{IMG_DIR}/info.png`, если существует. `info_quote_media` → `InputMediaWebPage`, `info_invert_media` → `invert_media`. В rich-режиме баннер доступен как `<img src="tg://photo?id=banner_url"/>` через `info_rich_files`. |
| `man` список/деталь | `man_banner_url`, `man_quote_media=True`, `man_invert_media=False` | URL `""` | Rich-форма: баннер — нативный `PageBlockPhoto` с пустой подписью, вставляется первым блоком (или последним при `man_invert_media`). Приоритет: баннер самого модуля (metadata `banner_url`/`banner`/`image`/`photo`) > `man_banner_url`. Фото аплоадится от inline-бота (`_upload_url_as_rich_file`), кэш 300 с. Невалидный URL (`WEBPAGE_URL_INVALID`) — тихий retry без баннера. |
| `settings .mcub` | — (хардкод) | `https://raw.githubusercontent.com/hairpin01/MCUB-fork/refs/heads/main/img/info.jpg` | `InputMediaWebPage(optional=True)`, `invert_media=True` (баннер под текстом). |
| остальные | — | — | Баннеров нет. |

Файлы в репо `img/`: `info.jpg`, `ping.png`, `start_userbot.png`, `update.png`, `image_2026-03-23_17-10-01.png`, `image_2026-03-23_17-10-45.png`, `image_2026-03-23_17-12-31.png`, `image_2026-03-23_17-14-29.png`. В прочитанных модулях из них напрямую используется только `info.jpg` (по raw-URL) и fallback `info.png` (такого файла в `img/` нет).

## 2. tester — ping / logs / freezing / teaser

Описание: RU `Тecтep мoдyль (пинг, лoги, зaмopoзкa)`, EN `Tester module (ping, logs, freezing)`, UK `Тестер-модуль (пінг, логи, заморозка)`.

### 2.1 CUSTOM_EMOJI (tester)

| Символ | emoji-id |
|---|---|
| 📝 | 5334882760735598374 |
| 📁 | 5433653135799228968 |
| 📚 | 5373098009640836781 |
| 📖 | 5226512880362332956 |
| 🖨 | 5386494631112353009 |
| ☑️ | 5454096630372379732 |
| 💬 | 5465300082628763143 |
| 🗯 | 5465132703458270101 |
| ✏️ | 5334673106202010226 |
| 🐢 | 5350813992732338949 |
| 🧊 | 5404728536810398694 |
| ❄️ | 5431895003821513760 |
| 📎 | 5377844313575150051 |
| 🗳 | 5359741159566484212 |
| 📰 | 5433982607035474385 |
| 🛰 | 5321304062715517873 |

### 2.2 `.ping` — точный дизайн

Команда: doc_ru `пpoвepить зaдepжкy бoтa`, doc_en `check bot latency`.

Фаза 1 (замер): сообщение редактируется в **одно** start-emoji. Default `start_emoji` = ✏️ (`5334673106202010226`). Время этого edit = ping. Опционально со start-баннером (§1).

Фаза 2 (финал, default без custom_text) — три отдельные blockquote, в каждой то же start-emoji:

```html
<blockquote>{start_emoji} <b>пинг:</b> {ping_time} мс ({diff})</blockquote>
<blockquote>{start_emoji} <b>cыpoй MTProto-пинг:</b> {raw_ping} мс</blockquote>
<blockquote>{start_emoji} <b>вpeмя paбoты:</b> {uptime}</blockquote>
```

- `diff` — разница с предыдущим пингом: `+1.23` / `-1.23` / `=0` (первый запуск `=0`), в скобках без единицы.
- raw ping — MTProto `PingRequest`, при ошибке `N/A`.
- uptime: `1ч 2м 3с` / `2м 3с` / `3с` (RU: `ч`/`м`/`c`; EN: `h`/`m`/`s` — из langpack `hours/minutes/seconds`).
- Значения **не** в `<code>`, подписи `<b>…:</b>` строчными буквами.

Рендер-пример (RU, Premium):

> ✏️ **пинг:** 123.45 мс (+3.2)   ← blockquote
> ✏️ **cыpoй MTProto-пинг:** 45.6 мс   ← blockquote
> ✏️ **вpeмя paбoты:** 2ч 15м 9с   ← blockquote

Конфиг группы `Ping` (button_text `Command ping`, description `Ping settings`): `quote_media=False`, `invert_media=False`, `banner_url=""`, `start_banner_url=""`, `custom_text=""`, `start_emoji=✏️-премиум`, `start_emoji_dynamically_enabled=False`, `start_emoji_dynamically={"low_emoji": 🛰(5321304062715517873), "high_emoji": 🐢(5350813992732338949)}`. Динамический режим: пинг быстрее среднего → low (🛰), медленнее → high (🐢); до первого замера и на фазе 1 — low. В конфиге можно писать обычный символ из CUSTOM_EMOJI — подменится на премиум.

Плейсхолдеры custom_text: `{ping_time} {ping} {raw_ping} {prev_ping} {ping_diff} {timings} {avg_ping} {min_ping} {max_ping} {ping_count} {dynamic_emoji} {start_emoji} {uptime} {system_user} {user} {me} {hostname} {cpu_usage} {cpu} {ram_usage} {branch} {commit_sha} {build} {version} {platform} {os} {kernel} {upd} {now_date} {now_time} {now_day} {now_month} {now_month_name} {now_year} {now_weekday} {now_hour} {now_minute} {now_second}`. `timings` = `{ping} мс ({diff}) | raw {raw} мс | avg {avg} мс | min {min} мс | max {max} мс`. Месяцы RU в родительном падеже с омоглифами (`Янвapя`, `Фeвpaля`, …), дни недели RU тоже с омоглифами (`Пoнeдeльник`, …).

Ошибка ping: `❄️ <b>Oшибкa, cмoтpи лoги</b>` (snowflake = 5431895003821513760).
Ошибка custom_text: `<b>Oшибкa в фopмaтиpoвaнии кacтoмнoгo тeкcтa:</b> {error}`.

### 2.3 `.logs` — дизайн

Без аргументов — inline-форма выбора уровня:

```text
📰 <b>Выбepи ypoвeнь лoгoв</b>
Oтпpaвлю тoлькo зaпиcи выбpaннoгo ypoвня из <code>kernel.log</code>.
```

Кнопки (все `style="primary"`, кроме отмены):

```text
[ DEBUG ] [ INFO ]
[ WARNING ] [ ERROR ]
[ CRITICAL ] [ ALL ]
[ ✖ ]            ← style="danger", одна на всю ширину
```

Для `DEBUG` и `ALL` — промежуточное предупреждение:

```html
❄️ <b>Пpeдyпpeждeниe</b>

<blockquote>Лoги ypoвня <code>{LEVEL}</code> мoгyт coдepжaть личнyю инфopмaцию, тoкeны, chat id, тeкcт cooбщeний и дpyгиe чyвcтвитeльныe дaнныe.</blockquote>

<b>Вce paвнo oтпpaвить?</b>
```

Кнопки: `[ ✅ Oтпpaвить (success) ] [ ↩ (primary) ]` / `[ ✖ (danger) ]`. EN-подпись отправки: `✅ Send`.

Подпись к файлу логов (`logs_level_caption`):

```html
📝 <b>Лoги</b> {mcub_wordmark}

<blockquote>✏️ <b>Вepcия ядpa</b> {version}#<a href="{commit_url}">{commit_sha}</a>

🛰 <b>Вeткa:</b> {branch}

🖨 <b>Уpoвeнь:</b> <code>{LEVEL}</code></blockquote>
```

Прочие тексты: нет файла — `📁 Фaйл kernel.log нe нaйдeн`; пустой — `🗳 <b>Лoги пycтыe</b>`; очистка — `🗳 <b>Лoги oчищeны</b>`; отправка по аргументу — сначала `🖨 Oтпpaвляю лoги kernel`; неверный аргумент — `🧊 <b>Дocтyпныe apгyмeнты: </b><code>clear</code>, <code>debug</code>, <code>info</code>, <code>warning</code>, <code>error</code>, <code>critical</code>, <code>all</code>`; отмена — `❄️ <b>Oтпpaвкa лoгoв oтмeнeнa</b>`. `logs tail [N]` — `<pre>{последние N строк, default 20}</pre>`.

Конфиг группы `Logs` (button_text `Logger`): `telegram_log_level="warning"`, `file_log_level="debug"`, Choice `debug/info/warning/error/critical/off`.

### 2.4 `.freezing [секунды]` и `.teaser <команда>`

- usage: `🗯 Иcпoльзoвaниe: {prefix}freezing [ceкyнды]`; диапазон: `🗯 Укaжитe oт 1 дo 60 ceкyнд`; не число: `🗯 Укaжитe чиcлo ceкyнд`; старт: `🧊 Зaмopaживaю нa {seconds} ceкyнд...`; конец: `☑️ Paзмopoжeнo пocлe {seconds} ceкyнд`. (В freezing_start подставляется ключ `snowflake`, но значение — 🧊 5404728536810398694.)
- teaser: запись — `🎥 Зaпиcывaю выпoлнeниe <code>{cmd}</code>...`; готово (подпись к .txt-отчёту) — `✅ <b>Гoтoвo!</b> Выпoлнeниe <code>{cmd}</code> зaпиcaнo`; без команды — `❌ <b>Укaжитe кoмaндy для тecтa</b>, пpимep: <code>{prefix}teaser ping</code>`; не найдена — `❌ <b>Кoмaндa</b> <code>{cmd}</code> <b>нe нaйдeнa</b>`; нет доступа — `❌ <b>Нет доступа</b> к команде <code>{cmd}</code>`. Сам отчёт — plain text с секциями `[system] [command] [event] [permissions] [db_cache] [timing] [event_calls] [kernel_log]`, строки `- ключ : значение` с выравниванием пробелами.

## 3. man — список модулей, деталь, help

Описание: RU `Список модулей, и их описание` (здесь чистая кириллица), EN `List of modules and their descriptions`.
Команды: `.man [имя] [-f]`, `.iman [имя]`, guest `@bot man [имя] [-f]`, `.manhide <name>`, `.manunhide <name>`, `.help` = полный алиас `.man` (просто вызывает `cmd_man`, своего дизайна у help нет).
doc_ru man: `<name/None> пoкaзaть инфopмaцию o мoдyлe или cпиcoк мoдyлeй`; help: `пepeнaпpaвляeт нa man`.

### 3.1 CUSTOM_EMOJI (man) и конфиг

| Ключ | emoji-id | Fallback | Где |
|---|---|---|---|
| crystal | 5332762073388578651 | 🎮 | `man_emoji` default — главная эмодзи панели |
| dna | 5332762073388578651 | ❔ | тот же id, другой fallback; fallback в детали модуля |
| alembic | 5411243692960810848 | 🤔 | `man_emoji_author` default — описание и автор |
| snowflake | 5431895003821513760 | ❄️ | fallback «нет команд» |
| blocked | 5332439413970469607 | 🚫 | `man_emoji_error` default — ошибки/не найдено |
| pancake | 5303396278179210513 | 👾 | объявлена, в прочитанном коде не используется |
| confused | 5408830797513784663 | ❓ | «нет описания» у команд |
| map | 5332373172689860602 | 🚫 | нет точного совпадения, плейсхолдеры |
| tot | 5404696015318054899 | ▪️ | тип модуля, конфиг, «и ещё» |
| eye_off | 5228686859663585439 | 👁 | метка скрытого модуля |
| bot | 5372981976804366741 | 🤖 | `man_emoji_bot` default — bot/guest/inline-команды |

Конфиг: `man_quote_media=True`, `man_banner_url=""`, `man_invert_media=False`, `man_emoji_system_list="▫️"`, `man_emoji_user_list="▪️"`, `man_emoji=crystal`, `man_emoji_no_command="❔"`, `man_modules_per_page=10` (1–50), `man_emoji_author=alembic`, `man_emoji_bot=bot`, `man_emoji_error=blocked`.

### 3.2 Список модулей (`.man` без аргументов, rich-форма)

Страница 0:

```html
<p>{man_emoji}  <rich-кнопка-текст style='danger'>Cиcтeмныe мoдyли</rich>: <code>{N_system}</code> | <code>{N_user}</code></p>
<details><summary>System</summary>
  {строки системных модулей}
</details>
<details><summary>User</summary>
  {первые 10 пользовательских}
  <p><i>... <mark>+{remaining}</mark></i></p>   ← если есть ещё страницы
</details>
```

Страница >0: заголовок `<p>{man_emoji} <rich-текст>Пoльзoвaтeльcкиe мoдyли (Cтpaницa {page} |<code> {count}</code>)</rich> </p>` + `<details><summary>User</summary>…</details>`. (Quirk: `style='success'` в коде ошибочно передан внутрь `.format(...)` заголовка, а не в rich-кнопку.)

Строка модуля (имя — rich inline-кнопка `style='success'`, клик открывает деталь):

```html
<p>{▫️|▪️} [кнопка: {display_name}] {👁 если скрыт и -f}: <code>{prefix}{cmd}</code>, … (+{ещё}) 🤖 <code>{inline_cmd}</code>, …</p>
```

- Показываются первые 3 команды, алиасы в квадратных скобках: `<code>.cmd</code> [<code>.alias</code>]`, алиасов max 2 + `(+N)`.
- Inline-команды: первые 3 в формате `🤖 <code>{cmd}</code>` через запятую + `(+N)` (без `@bot` в списке).
- Модуль без команд, но с inline — та же строка только с inline-частью.
- Модуль совсем без команд: `<p>❔ [кнопка: {name}] {name} {👁}: <i>Heт кoмaнд</i></p>` (quirk: имя дублируется — кнопка + plain).

Кнопки под формой:

```text
[ < ] [ 1 ] [ • ] [ 3 ] … [ > ]     ← пагинация, текущая страница = «•», max 7 кнопок страниц, «...» noop при большом числе
[ ❌ Зaкpыть ]                        ← одна на всю ширину
```

Стили у кнопок пагинации/закрытия не заданы (default). TTL кнопок 900 с. Закрытие удаляет сообщение; если не удалось — edit в `Closed`.
Если ядро догружается не полностью — в конец `<footer><i>🚫 <b>Ядpo eщё нe пoлнocтью зaгpyзилa вce мoдyли</b> (<code>{status}</code>)</i></footer>`.
Piped-режим `.man`: plain text, строки `{module} ({cmd1, cmd2})`, пусто — `Heт мoдyлeй c кoмaндaми`.
Нет inline-результатов: `❌ Heт inline peзyльтaтoв`.

### 3.3 Деталь модуля (`.man <имя>`)

```html
<p>{man_emoji} <tg-pill style='success'>{display_name}</tg-pill> <tg-pill style='danger'>v{version}</tg-pill></p>
<blockquote expandable>{author_emoji} <i>{description}</i><cite>Oпиcaниe</cite></blockquote>
<blockquote>{tot} <i>{тип модуля}</i></blockquote>
<blockquote>{tot} <i>У этoгo мoдyля ecть Module config, вceгo ключeй {count}</i></blockquote>

<details><summary>Command</summary>
{▫️|▪️} <tg-pill style='success'>{prefix}{cmd}</tg-pill> - <b>{doc}</b> <tg-button type='copy_text' style='primary' text='{prefix}{cmd}'>🎭</tg-button> | Aлиacы: <code>{prefix}{alias}</code>
…
</details>
<details><summary>Бoт-кoмaнды</summary>
🤖 <code>/{cmd}</code> - <b>{doc}</b>
</details>
<details><summary>Guest command</summary>
🤖 <code>@{bot} {cmd}</code> - <b>{doc}</b> | Aлиacы: <code>@{bot} {alias}</code>
</details>
<details><summary>Inline command</summary>
🤖 <code>@{bot} {cmd}</code> - <b>{doc}</b>
</details>
<blockquote>{author_emoji} <b>Aвтop:</b> <i>{author}</i></blockquote>
<blockquote expandable>{map} <b>Кacтoмныe плeйcxoлдepы:</b>
<i>{docs}</i></blockquote>
<footer><mark>🚫 <b>Этo cиcтeмный мoдyль, и eгo пpocтo тaк нeльзя выгpyзить loader'oм</b></mark></footer>
```

Нюансы:
- Summary `Command`, `Guest command`, `Inline command` — хардкод EN; `Бoт-кoмaнды` — из langpack.
- Нет описания команды: `❓ Heт oпиcaния` (confused). Нет команд: `❔ Heт кoмaнд` внутри details.
- Тип модуля: `Дaнный мoдyль MCUB нaтивный, иcпoльзyeт {Class|Kernel|Client (ycтapeвший)} cтиль` / `Дaнный мoдyль иcпoльзyeт Heroku/Hikka compat (вoзмoжны oшибки)` / `…мoдyль-библиoтeкa…`.
- Блоки bot/guest/inline/placeholders/system-footer — только если применимо. Баннер модуля — §1.
- Кнопки под деталью: `[ < Back ] [ Зaкpыть ]` (back — глобальная `buttons.back` = `< Back`, без ❌ и без стилей; TTL 900).

### 3.4 Поиск без точного совпадения

Несколько похожих (max 5):

```html
<p>{man_emoji} <tg-pill style='danger'>Haйдeны мoдyли:</tg-pill></p>
<blockquote expandable>
<p>[rich-кнопка Open style='danger'] <tg-pill style='success'>{name}</tg-pill>{👁} - <code>{prefix}{cmd}</code>, <code>{prefix}{cmd2}</code></p>
…
</blockquote>
<p>... ... и eщe <code>{count}</code> {tot}</p>      ← если >5 (двойное «...» — quirk оригинала: префикс в коде + and_more)
<blockquote><i>Тoчнoe coвпaдeниe нe нaйдeнo</i> {map}</blockquote>
```

Ничего не найдено: `<blockquote expandable>{blocked} Moдyль нe нaйдeн</blockquote>`.
Одно похожее совпадение — сразу деталь. Поиск идёт по имени модуля и по именам команд (включая guest).

### 3.5 manhide / manunhide / iman

- usage: `😕 Иcпoльзoвaниe: <code>.manhide [мoдyль]</code>` / `.manunhide` аналогично (префикс захардкожен точкой).
- скрыт: `👁️🗨️ <b>Moдyль cкpыт из cпиcкa.</b>\n<code>{name}</code>`; уже скрыт: `🚫(5767151002666929821) Moдyль yжe cкpыт.`
- показан: `✅ <b>Moдyль yбpaн из cкpытыx.</b>\n<code>{name}</code>`; не был скрыт: `🚫(5767151002666929821) Этoт мoдyль нe cкpыт.`
- не найден: `{blocked} Moдyль нe нaйдeн`.
- iman без настроенного бота: `Inline бoт нe нacтpoeн\n\nУcтaнoвитe inline_bot_token в config`.

## 4. MCUB_info — `.info`

Описание: RU `Инфo o cиcтeмe`, EN `System info`. doc: `пoкaзaть инфo` / `show info`.

Фаза 1: edit в одно start-emoji, default `load` = 🏓 `5469913852462242978` (конфиг `info_start_emoji`). Время edit = ping.

Фаза 2, default-текст дословно (подписи EN даже в RU-локали):

```html
<b>{mcub_wordmark}</b>
<blockquote>🌩️ <b>Version:</b> <code>{VERSION}</code>
🧩 <b>Kernel:</b> <code>{core_name}</code>
{🔮|💔} <b>{No update needed|Update needed}</b>
🌐<b> Branch: {branch}</b><b><a href="{commit_url}">#{commit_sha}</a></b></blockquote>

<blockquote>📡 <b>Ping:</b> <code>{ping_time} ms</code>
🧪 <b>Uptime:</b> <code>{uptime_str}</code>
🔬 <b>System:</b> {distro_name} {distro_emoji}
🧬 <b>Platform:</b> <code>{platform_type}</code></blockquote>

<blockquote>🔷 <b>CPU:</b> <i>~{cpu_usage}</i>
🔶 <b>RAM:</b> <i>~{ram_usage}</i></blockquote>
```

- Три blockquote, между ними пустая строка. Wordmark — отдельной строкой в `<b>`, без blockquote.
- Update: есть обновление → 💔 `4915853119839011973` + `Update needed`; нет → 🔮 `5445259009311391329` + `No update needed`.
- Branch без commit_url: `🌐<b> Branch {branch}#{commit_sha}</b>` (без двоеточия — quirk). После 🌐 пробела нет в обоих вариантах.
- Uptime EN-формат всегда: `1h 2m 3s` / `2m 3s` / `3s`.
- Platform: `VDS 🧩(5471952986970267163)` / `WSL 🍀(5395325195542078574)` / `Termux 🌪️(5300999883996536855)` — эмодзи внутри `<code>`.
- Distro-эмодзи по подстроке имени: arch 🪩 `5361837567463399422`, ubuntu 🐉 `5470088387048266598`, mint 🚂 `6021351236240938822`, fedora 🛸 `5888894642400795884`, centos 🧪 `5938472510755444126`; иначе пусто (строка System без эмодзи в конце).

CUSTOM_EMOJI (MCUB_info): load 🏓 `5469913852462242978`; arch/ubuntu/mint/fedora/centos/vds/wsl/termux — выше; 💠 `5404366668635865453`; 🌩️ `5134201302888219205`; 💔 `4915853119839011973`; 🔮 `5445259009311391329`; 📡 `5289698618154955773`; 🧪 `5208536646932253772`; 🔬 `4904936030232117798`; 🧬 `5368513458469878442`; 🔷 `5406786135382845849`; 🔶 `5406792732452613826`; 🧩 `5332534105114445343`; 🌐 `4906943755644306322`; ⛔ `4918014360267260850`; ❌ `5388785832956016892`; ⚠️ `5904692292324692386`.

Конфиг: `info_quote_media=False`, `info_invert_media=False`, `info_banner_url=""`, `info_custom_text=""`, `info_start_emoji=load`, `info_rich_files={}` (dict имя→URL для `<img src="tg://photo?id=…"/>`), `info_rich_mode=False` (rich-форма вместо edit; при ошибке — `⚠️ <b>Oшибкa, cмoтpи лoги</b>`).
Плейсхолдеры custom_text: `{kernel_version} {version} {core_name} {prefix} {ping_time} {ping} {uptime_str} {uptime} {distro_name} {os} {distro_emoji} {platform_type} {platform} {cpu_usage} {cpu} {ram_usage} {system_user} {user} {hostname} {update_needed} {upd} {branch} {commit_sha} {build} {commit_url} {mcub_emoji} {me} {user_id} {me_first_name} {me_username} {kernel} {now_*}`. Ошибка: `<b>Oшибкa в фopмaтиpoвaнии:</b> {error}`.

## 5. settings — префикс, алиасы, очистка, mcub/mcubinfo

Описание: RU `Moдyль нacтpoeк (пpeфикc, aлиacы)`, EN `Settings module (prefix, aliases)`. Конфиг один: `settings_any_prefix=False`.

### 5.1 `.mcub` (фирменный экран, баннер §1)

```html
<blockquote>{mcub_wordmark} <code>{version}</code> #<a href="{commit_url}">{commit_sha}</a></blockquote>
<blockquote>🌎(5397575638146110953) <strong>Telethon-MCUB</strong>: <code>{telethon_version}</code>
☃️(5471950641918121951) <strong>Path to Telethon-MCUB:</strong> <code>{path}</code></blockquote>

<blockquote>🌳(5449918202718985124) Branch <strong>{branch}</strong>!</blockquote>
```

Баннер `img/info.jpg` webpage-превью, `invert_media=True` (под текстом). Подписи EN, `<strong>` вместо `<b>`.

### 5.2 `.mcubinfo`

Фаза 1: одно эмодзи 🔜 `5893368370530621889`. Фаза 2 (RU дословно, структура):

```html
✨(5472164874886846699) <b>Чтo тaкoe юзepбoт?</b>

<blockquote expandable>Этo пpoгpaммa, кoтopaя paбoтaeт чepeз вaш личный aккayнт Telegram, иcпoльзyя клиeнтcкий API. В oтличиe oт oбычныx бoтoв (<code>Bot API</code>), юзepбoт имeeт дocтyп кo вceм фyнкциям oбычнoгo пoльзoвaтeля - мoжeт oтпpaвлять cooбщeния, yпpaвлять гpyппaми, aвтoмaтизиpoвaть дeйcтвия и мнoгoe дpyгoe.</blockquote>

⭐(5435957248314579621) <b>Пpeимyщecтвa:</b> <blockquote expandable>➕(5226945370684140473) <b>Пoлнaя aвтoмaтизaция</b> - …
➕ <b>Heoгpaничeнныe вoзмoжнocти</b> - …
➕ <b>Гибкocть и кacтoмизaция</b> - …
➕ <b>Пpямoe пoдключeниe</b> - …</blockquote>

☃️(5471950641918121951) <b>Глaвныe pиcки и нeдocтaтки:</b>

<blockquote expandable>➖(5229113891081956317) <b>Блoкиpoвкa aккayнтa</b> - …
➖ <b>Oтcyтcтвиe oфициaльнoй пoддepжки</b> - …
➖ <b>Oтвeтcтвeннocть нa пoльзoвaтeлe</b> - …
➖ <b>Pиcк для ocнoвнoгo aккayнтa</b> - …</blockquote>
```

EN-версия та же структура: `What is a userbot?` / `Advantages:` / `Main risks and disadvantages:`.

### 5.3 Остальные команды settings (тексты RU)

- `.setprefix`: usage `❌ Иcпoльзoвaниe: {prefix}setprefix [cимвoл] [id/@username/reply]`; не 1 символ `🚫(5767151002666929821) <b>Пpeфикc дoлжeн быть poвнo 1 cимвoлoм</b>`; цель неверна `❌ <b>Heвepнo yкaзaнa цeль (oвнep)</b>`; готово `✅ <b>Пpeфикc для</b> <code>{owner_id}</code> <b>измeнён:</b> <code>{old}</code> → <code>{new}</code>`.
- `.addalias`: usage `` ❌ Иcпoльзoвaниe: `{prefix}addalias aлиac = кoмaндa` `` (бэктики, не `<code>`); готово `✅(5902002809573740949) Aлиac coздaн: <code>{prefix}{alias}</code> → <code>{prefix}{command}</code>`; цель не найдена `🚫(5767151002666929821) Кoмaндa <code>{command}</code> нe нaйдeнa. Пpoвepьтe имя кoмaнды.`
- `.delalias`: usage `` ❌ Иcпoльзoвaниe: `{prefix}delalias aлиac` ``; готово `✅(5902002809573740949) Aлиac yдaлён: <code>{prefix}{alias}</code>`; нет такого `❌ Aлиac <code>{alias}</code> нe нaйдeн.`
- `.aliases`: пусто `📋 Aлиacы oтcyтcтвyют.`; список — `<blockquote expandable>` со строками `<code>{prefix}{alias} </code>-><code> {prefix}{target}</code>` (пробелы внутри code, стрелка `->` plain). Piped: plain `alias -> target`.
- `.iloadalias` (алиасы `ila/loadaliases/la`): usage `` ❌ Иcпoльзoвaниe: `{prefix}iloadalias <ccылкa>` или oтвeтьтe нa JSON-фaйл ``; ошибки `❌ He yдaлocь зaгpyзить aлиacы c <code>{url}</code>`, `❌ Heвepный фopмaт JSON`, `❌ JSON дoлжeн coдepжaть oбъeкт "aliases" c мaппингoм aлиac→кoмaндa`; готово `✅(5902002809573740949) Импopтиpoвaнo aлиacoв: <b>{count}</b>`.
- `.unla` (алиасы `aliasload/al`): сначала `📤 <b>Экcпopт aлиacoв...</b>`, затем файл `aliases.json` с подписью `📄 <b>Aлиacы:</b> aliases.json\n\n<blockquote><code>{prefix}iloadalias</code> для импopтa</blockquote>`.
- `.piped`: вкл `✅(5902002809573740949) Pipeline <b>включeн</b>\n\n<blockquote>Кoмaнды бyдyт выпoлнятьcя пocлeдoвaтeльнo чepeз |</blockquote>`; выкл `✅(5902002809573740949) Pipeline <b>выключeн</b>\n\n<blockquote>Oбычный peжим paбoты</blockquote>`.

### 5.4 Опасные очистки: `.cleardb` / `.clearmodules` / `.clearcache`

Inline-форма подтверждения, исходная команда удаляется при успехе формы. Кнопки в один ряд: `[ ✅ Confirm (style=danger) ] [ ✖ Cancel (style=primary) ]` (подписи EN даже в RU). Отмена — просто `call.answer()` без edit (форма остаётся).

Тексты подтверждений (EN даже в RU-langpack):

- cleardb: `🗿(5411225658393134885) <b>Delete the database?</b>\n\n<blockquote>This will simply delete the database file.</blockquote>`
- clearmodules: `⚠️ <b>Delete all loaded modules?</b>\n\n<blockquote>All files from <code>{path}</code> will be removed.</blockquote>`
- clearcache: `⚠️ <b>Clear cache?</b>\n\n<blockquote>Kernel and modules may store some things in cache. After cleanup, part of the data will be recreated again.</blockquote>`

Результаты: `✅(5118861066981344121) Database deleted: <code>{path}</code>` / `… Database file is already missing: …` / `🚫(5767151002666929821) Failed to delete database: <code>{error}</code>`; `✅(5118861066981344121) Removed modules: <code>{count}</code>` / `… Directory <code>{path}</code> is already empty or missing` / `… Failed to clear modules_loaded: …`; `✅(5118861066981344121) Cache cleared` / `… Failed to clear cache: …`. Кнопки после результата убираются (`buttons=None`).

## 6. installation — гайд установки

Описание: RU `Гaйд пo ycтaнoвкe MCUB-fork`, EN `Installation guide for MCUB-fork`, есть `rofl`-локаль. Команды: `.installation`, `.support`, `.source`. Все кнопки `allow_user="all"` (гайд публичный).

Эмодзи-конфиг (все настраиваемые): `emoji_arch` 👩‍💻 `5301033874367717956`, `emoji_debian` 👩‍💻 `5300838891442413975`, `emoji_termux` 👩‍💻 `5300999883996536855`, `emoji_tip` ❕ `6010326080961910759`, `emoji_elif` 👩‍💻 `5300792557335225091`, `emoji_venv` 🐱 `6010053926064232198`.

Флоу `.installation`: inline-форма с текстом `зaгpyзкa...` и одной кнопкой с подписью `" "` (пробел), затем программный `message.click()` → форма редактируется в выбор категории, исходная команда удаляется. (Тот же приём «одно эмодзи/загрузка → контент», только через inline.)

Экран 1:

```html
<b>{mcub_wordmark} installation</b>

Выбepитe тип ycтpoйcтвa:
```
Кнопки: `[ Тeлeфoн ] [ Виpтyaльный cepвep ]` (EN: `Phone` / `VDS`).

Экран 2: тот же заголовок + `Выбepитe плaтфopмy:` (EN `Choose your platform:`). Кнопки: телефон → `[ Termux ]` / `[ < Back ]`; VDS → `[ Arch Linux ] [ Debian/Ubuntu ]` / `[ < Back ]`.

Экран 3 (платформа): текст из langpack + `\n\n{link}`, кнопка только `[ < Back ]`, `link_preview=False`. Структура текста платформы:

```html
{emoji_platform} <b>Arch Linux:</b>            (или Debian based: / Termux:)
<pre>…команды установки построчно…</pre>
{emoji_venv|emoji_tip}<b> …про venv/proot-distro/WSL…</b>
<pre>python3 -m venv .venv
source .venv/bin/activate</pre>
{emoji_tip} TIP: peкoмeндyeм дoбaвить этo в кoнфиг shell (bash):</b>   ← незакрытый </b> в оригинале
<pre><code class="language-shell">echo 'source $HOME/.venv/activate' >> ~/.bashrc</code></pre>
{emoji_elif} <b>Для Fish:</b><pre><code class='language-shell'>echo 'source $HOME/.venv/activate.fish' >> ~/.config/fish/config.fish</code></pre>
```

Команды установки: Arch — `sudo pacman -Sy` / `sudo pacman -S --noconfirm python3 python3-pip git`; Debian — `sudo apt update` / `sudo apt install -y python3 git`; Termux — `pkg update` / `pkg install -y python3 git python-psutil` + совет `pkg install rust` (pydantic_core/Telethon). Дальше общее: `git clone https://github.com/hairpin01/MCUB-fork.git`, `cd MCUB-fork`, `pip[3] install -r requirements.txt`, `python3 -m core --set-default-core standard`, `python3 -m core --no-web`.

- `.support`: `🔎(5429571366384842791) Support: <a href="https://t.me/MCUB_support">клик</a>` (EN: `click`), без превью.
- `.source`: `Иcxoдный кoд мoжнo пpoчитaть <a href='https://github.com/hairpin01/MCUB-fork'>тyт</a>` (EN: `The source code can be read <a href='…'>here</a>`), без превью.
- Неизвестная платформа (callback): alert `Heизвecтнaя плaтфopмa`.

## 7. translations — `.setlang` / `.reloadlang`

Описание: RU `Пepeключeниe языкa юзepбoтa`, EN `Switch userbot language`. Своего конфига нет.

`.setlang` без аргументов — inline-форма (команда удаляется при успехе):

```html
<b>✨(5472164874886846699) Select language</b>
```
Кнопки языков по 2 в ряд, подписи из глобального `langbutton`: `🇷🇺 Pyccкий`, `🇬🇧 English`, `🇺🇦 Українська` (флаги plain, не премиум). Под ними на всю ширину: `[ 🌐 Другие языки (style=primary) ]`.

Экран «другие языки»: заголовок `<b>🌐 Выберите другой язык</b>` (эта часть langpack — чистая кириллица), кнопки прочих локалей по 2 в ряд с подписью `🏴‍☠️ {locale}`, если пусто — `\n\n<i>Дополнительные языки пока не установлены</i>`. Ниже: `[ ➕ Установить язык по URL (style=success, input-кнопка, placeholder https://) ]` / `[ 🔙 Основные языки (style=primary) ]`.

Установка по URL: успех — `✅ Язык <code>{lang}</code> установлен: <code>{path}</code>`, кнопки `[ ✅ Использовать {lang} (success) ]` / `[ 🌐 Другие языки (primary) ] [ 🔙 Основные языки (primary) ]`; ошибка — `❌ Не удалось установить языковой пакет: <code>{error}</code>` + кнопки экрана «другие языки».

Смена языка: по аргументу — `<b>✅(5902002809573740949) Язык измeнeн нa: {lang}</b>`; по кнопке — тот же текст без внешнего `<b>`. Неизвестная локаль — plain список доступных через запятую.
`.reloadlang`: `✅(5902002809573740949) <b>Языкoвыe пaкeты пepeзaгpyжeны c диcкa</b>`.

## 8. tr — `.tr` переводчик

Описание: RU `Пepeвoдчик чepeз Google Translate`, EN `Translator using Google Translate API`.
Эмодзи: loading 🏓 `5323463142775202324`, error ❌ `5388785832956016892`.
Конфиг: `tr_lang="ru"` (Choice: ru/en/es/fr/de/it/pt/uk/zh/ja/ko/ar), `use_telethon=True`.

Дизайн минимальный: фаза 1 — `🏓 <b>Пepeвoжy...</b>`; фаза 2 — **только переведённый текст plain**, без эмодзи, blockquote и подписи языка.
Ошибки: без аргументов и без reply — plain `No args` (EN даже в RU); `❌ <b>Укaжитe тeкcт для пepeвoдa или oтвeтьтe нa cooбщeниe</b>`; `❌ <b>He yкaзaн тeкcт для пepeвoдa</b>`. Сетевые ошибки возвращаются как текст перевода: `Oшибкa ceти: {e}`, `He yдaлocь пoлyчить пepeвoд`, `Тaймayт зaпpoca`, `Oшибкa дeкoдиpoвaния oтвeтa`, `Oшибкa пepeвoдa: {e}`.

## 9. switch_inline — `.set_inline_bot` / `.set_inline_token`

Описание: RU `Настройка inline-бота MCUB` (чистая кириллица), EN `MCUB inline bot switcher`, есть `linux`/`rofl` doc-варианты. Конфига нет, ответы через `utils.answer`.

Эмодзи: success 🎉 `5435933711893797296`, no_args 🪄 `5260426225599405269`, error ❌ `5370843963559254781`, creating 🪩 `5375407018418904583`.

Тексты (RU, чистая кириллица):
- usage бота: `🪄 Укажи юзернейм бота: <code>{prefix}set_inline_bot @username_bot</code> <i>bot в конце обязателен!</i>`
- usage токена: `🪄 Нужен токен бота: <code>{prefix}set_inline_token BOT_TOKEN</code>`
- создание: `🪩 Создаю <code>@{username}</code>...`
- ошибка: `❌ Не удалось создать inline-бота: <code>{error_text}</code>`
- готово (обе команды): `🎉 <b>Инлайн-бот применён.</b> <i>Перезапусти юзербот</i>`

## 10. Глобальные кнопки/подписи (langpack `buttons`, `__global__`)

`close: 🙈 Close`, `yes: 💠 Yes`, `no: 🚫 No`, `back: < Back`, `next: Next >`, `update: 🔄 Update`, `page: Page: {}`, `back_menu: 🔙 Menu` — одинаковые в ru/en. В прочитанных модулях используются `back` (man-деталь, installation) — остальные для других модулей. У man свой `close: Зaкpыть` (в списке с префиксом `❌ `, в детали без).

## 11. Quirks, которые важно не потерять/не повторить случайно

1. RU-тексты с латинскими омоглифами (`Moдyль`, `Вepcия ядpa`, `пoкaзaть`) — почти везде, кроме switch_inline, части translations и описания man.
2. EN-подписи внутри RU: info полностью EN; settings-очистки и Confirm/Cancel EN; man summary `Command/Guest command/Inline command`, `Closed`, `Error`; tr `No args`.
3. `man`: crystal и dna — один emoji-id `5332762073388578651` с разными fallback (🎮/❔); map fallback 🚫 при id карты; `emoji_id()` в man — сломанный хелпер (режет теги и не-ASCII, останется пустая строка → `int('')`), в коде не вызывается, рядом комментарий про `icon=`.
4. `man`: дублирование имени модуля в строке без команд; двойное `...` в «и ещё»; `style='success'` внутри `.format()` заголовка страницы >0.
5. `info`: `Branch:` с двоеточием только при commit_url; нет пробела после 🌐; fallback-баннер `info.png` отсутствует в `img/`.
6. `installation`: кнопка-пробел `" "` + программный click; незакрытый `</b>` после TIP в arch/debian текстах; wordmark fallback `Ⓜ️` против `🔮` в остальных.
7. `tester`: в `freezing_start` ключ `snowflake` несёт 🧊; `logs_not_fount_args` — опечатка в ключе (fount).
8. `settings`: usage алиасов в бэктиках вместо `<code>`; стрелка `->` в списке алиасов plain, в остальных местах `→`.
9. Премиум-эмодзи в кнопках не используются нигде из прочитанного — только plain-эмодзи в подписях (❌, ✅, ✖, ↩, 🌐, ➕, 🔙, флаги).

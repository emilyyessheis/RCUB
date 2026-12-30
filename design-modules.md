# RCUB — дизайн модулей: команды, doc, тексты, кнопки

Источник: 10 файлов из `~/workspace/rcub/original/core/modules/`. Код не запускался и не импортировался — только чтение/AST-разбор исходников.

**Важно про тексты:** почти все пользовательские тексты в этих файлах НЕ лежат литералами — модуль держит только `strings = {"name": "..."}` и обращается по ключам (`self.strings["..."]`, `self.strings("...", ...)`, `t("...")`, `lang["..."]`). Сами значения подтягиваются внешним механизмом `Strings` (переводы вне этих 10 файлов). Поэтому ниже по каждому файлу выписаны: все ключи текстов (с числом обращений и первой строкой), весь хардкод HTML, который реально есть в файле, эмодзи-словари и все вызовы кнопок (`Button.*`, `self.Button.rich.inline`, `make_cb_button`, rich `<tg-button>` — в хардкоде) с их подписями-ключами/литералами, callback-данными и `style`.

Итого команд-декораторов: **48**. doc_ru/doc_en/doc_uk выписаны дословно, включая латинские гомоглифы в русском тексте, как в исходниках.

| Файл | Команд | Button.*/make_cb_button | Ключей текстов | Хардкод HTML-строк |
|---|---:|---:|---:|---:|
| `loader.py` | 7 | 16 | 150 | 63 |
| `config.py` | 4 | 93 | 80 | 71 |
| `terminal.py` | 5 | 4 | 29 | 83 |
| `evaluator.py` | 5 | 0 | 19 | 47 |
| `security_module.py` | 11 | 35 | 67 | 23 |
| `command.py` | 5 | 15 | 34 | 26 |
| `log_bot.py` | 1 | 3 | 37 | 10 |
| `updates.py` | 3 | 3 | 16 | 7 |
| `api_protection.py` | 4 | 6 | 17 | 5 |
| `userbot-backup.py` | 3 | 2 | 35 | 14 |

## `loader.py` (3516 строк)

### Мета

- L134 `class Loader`: `name` = `loader`; `version` = `1.1.5`; `author` = `@Hairpin00`; `description` = `{'ru': 'Зaгpyзчик мoдyлeй', 'uk': 'Завантажувач модулів', 'en': 'Module loader'}`; `strings` = `{'name': 'loader'}`

### Эмодзи-словарь `CUSTOM_EMOJI` (L88, 29 шт.)

`loading`→`<tg-emoji emoji-id="5893368370530621889">🔜</tg-emoji>`, `dependencies`→`<tg-emoji emoji-id="5328311576736833844">🟠</tg-emoji>`, `confused`→`<tg-emoji emoji-id="5249119354825487565">🫨</tg-emoji>`, `error`→`<tg-emoji emoji-id="5370843963559254781">😖</tg-emoji>`, `file`→`<tg-emoji emoji-id="5269353173390225894">💾</tg-emoji>`, `process`→`<tg-emoji emoji-id="5426958067763804056">⏳</tg-emoji>`, `blocked`→`<tg-emoji emoji-id="5431895003821513760">🚫</tg-emoji>`, `warning`→`<tg-emoji emoji-id="5409235172979672859">⚠️</tg-emoji>`, `stone`→`<tg-emoji emoji-id="4904687665158292410">🗿</tg-emoji>`, `idea`→`<tg-emoji emoji-id="5411134407517964108">💡</tg-emoji>`, `success`→`<tg-emoji emoji-id="5118861066981344121">✅</tg-emoji>`, `test`→`<tg-emoji emoji-id="5134183530313548836">🧪</tg-emoji>`, `crystal`→`<tg-emoji emoji-id="5368585403467048206">🪬</tg-emoji>`, `sparkle`→`<tg-emoji emoji-id="5426900601101374618">🪩</tg-emoji>`, `folder`→`<tg-emoji emoji-id="5217444336089714383">📂</tg-emoji>`, `upload`→`<tg-emoji emoji-id="5253526631221307799">📤</tg-emoji>`, `shield`→`<tg-emoji emoji-id="5253671358734281000">🛡</tg-emoji>`, `angel`→`<tg-emoji emoji-id="5404521025465518254">😇</tg-emoji>`, `nerd`→`<tg-emoji emoji-id="5465154440287757794">🤓</tg-emoji>`, `cloud`→`<tg-emoji emoji-id="5370947515220761242">🌩</tg-emoji>`, `reload`→`<tg-emoji emoji-id="5893368370530621889">🔜</tg-emoji>`, `convert`→`<tg-emoji emoji-id="5332600281970517875">🔄</tg-emoji>`, `download`→`<tg-emoji emoji-id="5469785308386041323">⬇️</tg-emoji>`, `no_cmd`→`<tg-emoji emoji-id="5429428837895141860">🫨</tg-emoji>`, `author`→`<tg-emoji emoji-id="5332630862137685609">💖</tg-emoji>`, `lib`→`<tg-emoji emoji-id="5359785904535774578">💼</tg-emoji>`, `bot`→`<tg-emoji emoji-id="5372981976804366741">🤖</tg-emoji>`, `wait`→`<tg-emoji emoji-id="5326015457155620929">🧳</tg-emoji>`, `link`→`<tg-emoji emoji-id="5411527152212411235">🔗</tg-emoji>`

### `RANDOM_EMOJIS` (L120)

`['ಠ_ಠ', '( ཀ ʖ̯ ཀ)', '(◕‿◕✿)', '(つ･･)つ', '༼つ◕_◕༽つ', '(•_•)', '☜(ﾟヮﾟ☜)', '(☞ﾟヮﾟ)☞', 'ʕ•ᴥ•ʔ', '(づ￣ ³￣)づ']`

### Команды (7)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 1907 | `@command` | `iload` | `cmd_iload` | <reply> load module from reply | <oтвeт> зaгpyзить мoдyль из oтвeтa | alias=['im', 'loadmod', 'lm']; doc_uk=<відповідь> завантажити модуль з відповіді |
| 2721 | `@command` | `dlm` | `cmd_dlm` | <URL/[-send] [name]/[-list] [name/None]> download and install module from URL or repo | <URL/[-send] [name]/[-list] [name/None]> cкaчaть и ycтaнoвить мoдyль из URL или peпoзитopия | alias=dlmod; doc_uk=<URL/[-send] [name]/[-list] [name/None]> завантажити та встановити модуль з URL або репозиторію |
| 2900 | `@command` | `um` | `cmd_um` | <n> unload module by name, -f to wipe module data | <имя> выгpyзить мoдyль пo имeни, -f для yдaлeния дaнныx мoдyля | alias=['unloadmod', 'ulm']; doc_uk=<ім'я> вивантажити модуль за ім'ям, -f для видалення даних модуля |
| 3036 | `@command` | `unlm` | `cmd_unlm` | <n> unload module as file | <имя> выгpyзить мoдyль видe фaйл | doc_uk=<ім'я> вивантажити модуль як файл |
| 3115 | `@command` | `reload` | `cmd_reload` | <name/None> reload module(s) | <имя/нeчeгo> пepeзaгpyзить мoдyль или мoдyли | doc_uk=<ім'я/нічого> перезавантажити модуль або модулі |
| 3466 | `@command` | `addrepo` | `cmd_addrepo` | <URL> add module repository URL | <URL> дoбaвить URL peпoзитopия мoдyлeй | doc_uk=<URL> додати URL репозиторію модулів |
| 3493 | `@command` | `delrepo` | `cmd_delrepo` | <ID> remove module repository | <ID> yдaлить peпoзитopий мoдyлeй | doc_uk=<ID> видалити репозиторій модулів |

### Inline/callback-хендлеры (2)

- L188 `register_inline_handler`: `self.kernel.register_inline_handler("catalog", self._catalog_inline_handler)`
- L194 `register_callback_handler`: `self.kernel.register_callback_handler( "catalog_", self._catalog_callback_handler )`

### Кнопки `Button.*` (16 вызовов; style: {'primary': 11, 'success': 3, None: 2})

- L554 `Button.inline` style=`primary`: `Button.inline( self.strings["btn_back"], f"catalog_{repo_index}_{page - 1}".encode(), style="primary", )`
- L562 `Button.inline` style=`primary`: `Button.inline( self.strings["btn_next"], f"catalog_{repo_index}_{page + 1}".encode(), style="primary", )`
- L574 `Button.inline` style=`primary`: `Button.inline( f"{i + 1}", f"catalog_{i}_1".encode(), style="primary" )`
- L583 `Button.self.Button.input` style=`primary`: `self.Button.input( self.strings["catalog_search_repo_btn"], self._catalog_search_input, allow_user=getattr(event, "sender_id", None), style="primary", data={ "event": event, "scope": "repo", "repo_index": repo_index, }, )`
- L594 `Button.self.Button.input` style=`success`: `self.Button.input( self.strings["catalog_search_all_btn"], self._catalog_search_input, allow_user=getattr(event, "sender_id", None), style="success", data={"event": event, "scope": "all", "repo_index": repo_index}, )`
- L605 `Button.inline` style=`primary`: `Button.inline( self.strings["catalog_back_btn"], b"catalog_main", style="primary", )`
- L626 `Button.inline` style=`success`: `Button.inline( self.strings["catalog_install_btn"], b"catalog_install", style="success", )`
- L633 `Button.inline` style=`primary`: `Button.inline( self.strings["catalog_open_btn"], b"catalog_0_1", style="primary" )`
- L644 `Button.self.Button.input` style=`success`: `self.Button.input( self.strings["catalog_install_input_btn"], self._catalog_install_input, allow_user=getattr(event, "sender_id", None), style="success", data={"event": event}, )`
- L653 `Button.inline` style=`primary`: `Button.inline( self.strings["catalog_back_btn"], b"catalog_main", style="primary" )`
- L699 `Button.inline` style=`primary`: `Button.inline( self.strings["catalog_back_btn"], b"catalog_main", style="primary", )`
- L744 `Button.inline` style=`primary`: `Button.inline( self.strings["btn_back"], f"catalog_search_{session_id}_{page - 1}".encode(), style="primary", )`
- L752 `Button.inline` style=`primary`: `Button.inline( self.strings["btn_next"], f"catalog_search_{session_id}_{page + 1}".encode(), style="primary", )`
- L762 `Button.inline` style=`primary`: `Button.inline( self.strings["catalog_back_btn"], f"catalog_{repo_index}_1".encode(), style="primary", )`
- L883 `make_cb_button`: `make_cb_button( self.kernel, f"{item['repo_index'] + 1}. {clean_name}", self._dlm_repo_session_callback, args=[session_uuid, str(item["repo_index"])], ttl=300, )`
- L894 `make_cb_button`: `make_cb_button( self.kernel, re.sub(r"<[^>]+>", "", self.strings["dlm_repo_choice_cancel"]), self._dlm_repo_session_callback, args=[session_uuid, "cancel"], ttl=300, )`

### ConfigValue — видимы в cfg-меню (3)

- L145: `ConfigValue( "loader_protect_system", True, description="Protect system modules from being overwritten", validator=Boolean(), )`
- L151: `ConfigValue( "loader_show_banners", True, description="Show module banners in loaded modules list", validator=Boolean(), )`
- L157: `ConfigValue( "loader_allow_hikka_modules", True, description="Allow loading Hikka/Heroku compatible modules", validator=Boolean(), )`

### Ключи текстов `strings/lang/t/s[...]` (150 уникальных, значения — во внешних Strings, в этом файле их нет)

`addrepo_usage`×1(L3477), `aliases_text`×2(L1763), `and_more`×1(L3232), `angel`×2(L1323), `author`×4(L1874), `blocked`×17(L1004), `bot`×2(L1752), `btn_back`×2(L745), `btn_next`×2(L753), `catalog_back_btn`×4(L654), `catalog_custom`×1(L537), `catalog_error`×1(L620), `catalog_install_btn`×1(L627), `catalog_install_input_btn`×1(L645), `catalog_install_menu`×1(L641), `catalog_main_menu`×1(L623), `catalog_open_btn`×1(L634), `catalog_page`×2(L546), `catalog_search_all_btn`×1(L595), `catalog_search_empty`×1(L732), `catalog_search_expired`×1(L697), `catalog_search_repo_btn`×1(L584), `catalog_search_result`×1(L734), `catalog_title`×1(L535), `cloud`×1(L2832), `command_line`×2(L1723), `conflict_system`×1(L2672), `conflict_system_alt`×1(L1634), `conflict_user`×1(L2684), `conflict_user_alt`×1(L1644), `confused`×11(L1002), `crystal`×6(L1725), `delrepo_usage`×1(L3504), `dependencies`×3(L3362), `dlm_list_errors`×1(L2782), `dlm_list_failed`×1(L2788), `dlm_list_loading`×1(L2756), `dlm_list_title`×1(L2776), `dlm_repo_choice_cancel`×1(L896), `dlm_repo_choice_cancelled`×1(L947), `dlm_repo_choice_expired`×2(L942), `dlm_repo_choice_title`×1(L909), `dlm_searching`×1(L2799), `dlm_send_usage`×1(L2861), `dlm_usage`×1(L2740), `download`×1(L1240), `downloading_module`×1(L1239), `error`×6(L1979), `failed_module`×1(L3230), `file`×3(L3106), `file_sent_caption`×1(L1315), `file_upload_caption`×1(L3104), `folder`×4(L2778), `hikka_disabled`×2(L1424), `hikka_no_compat`×2(L1432), `idea`×14(L1870), `install_failed`×6(L1619), `installing`×3(L2495), `installing_deps`×3(L3360), `lib`×5(L1880), `loading`×10(L678), `log_aliases_found`×1(L1743), `log_author`×2(L1216), `log_checking_compatibility`×1(L2510), `log_checking_repo`×2(L817), `log_checking_repos`×1(L1162), `log_commands_found`×1(L1715), `log_conflict`×2(L1628), `log_critical`×2(L1660), `log_deps_found`×2(L1339), `log_deps_installer_missing`×1(L1796), `log_description`×2(L1219), `log_download_exception`×1(L1146), `log_download_failed`×1(L1132), `log_download_success`×1(L1126), `log_download_url`×2(L1058), `log_downloaded`×1(L2322), `log_downloading`×1(L2320), `log_file_read`×1(L2326), `log_file_sent`×1(L1331), `log_filename`×1(L2507), `log_found_in_repo`×3(L835), `log_getting_metadata`×2(L1215), `log_guest_commands_found`×1(L1754), `log_hikka_detected`×2(L1420), `log_install_error`×3(L1608), `log_install_mode`×1(L1335), `log_loading_module`×1(L2575), `log_loading_to_kernel`×1(L1417), `log_mode`×1(L1048), `log_module_loaded`×1(L2588), `log_module_loaded_kernel`×2(L1541), `log_not_found_in_repo`×3(L837), `log_removing_old`×2(L1358), `log_repo_error`×2(L841), `log_saving_file`×1(L1413), `log_saving_for_send`×1(L1302), `log_start`×2(L1041), `log_system_module_protected`×1(L1391), `log_traceback`×2(L1663), `log_type`×1(L1051), `log_using_repo`×1(L1166), `log_version`×2(L1217), `module_file_not_found`×2(L3091), `module_info`×1(L2820), `module_loaded`×4(L1865), `module_not_found`×1(L2845), `module_not_found_repos`×2(L1205), `module_not_found_um`×2(L3060), `module_protection_unlm`×1(L3078), `no_cmd`×2(L1721), `no_cmd_desc`×2(L1721), `no_commands`×1(L3444), `no_modules`×1(L3139), `no_modules_catalog`×1(L544), `placeholders_block`×1(L1813), `placeholders_title`×1(L1815), `process`×1(L3017), `reload`×2(L3333), `reload_all`×1(L3144), `reload_all_failed`×1(L3249), `reload_all_partial`×1(L3237), `reload_all_success`×1(L3270), `reload_all_success_one`×1(L3260), `reload_error`×1(L3463), `reload_success`×1(L3450), `reloading`×1(L3332), `reply_to_py`×2(L1917), `sending_module`×1(L1308), `shield`×2(L1636), `starting_install`×3(L1262), `success`×11(L1867), `system_module_install_attempt`×7(L1000), `system_module_unload_attempt`×1(L3407), `system_module_update_attempt`×2(L2283), `um_data_wiped`×1(L3018), `um_failed_header`×1(L3023), `um_not_found`×1(L2940), `um_success_header`×1(L3007), `um_system_module`×3(L2946), `um_usage`×1(L2912), `unlm_usage`×1(L3047), `updating`×2(L2492), `updating_version`×2(L2485), `upload`×2(L3099), `uploading_module`×1(L3097), `url_download_error`×1(L1138), `url_exception`×2(L1114), `wait`×2(L2749), `warning`×30(L1917)

### Хардкод HTML-текстов в файле (63 строк с разметкой; f-строки показаны с `{…}`)

- L89: `<tg-emoji emoji-id="5893368370530621889">🔜</tg-emoji>`
- L90: `<tg-emoji emoji-id="5328311576736833844">🟠</tg-emoji>`
- L91: `<tg-emoji emoji-id="5249119354825487565">🫨</tg-emoji>`
- L92: `<tg-emoji emoji-id="5370843963559254781">😖</tg-emoji>`
- L93: `<tg-emoji emoji-id="5269353173390225894">💾</tg-emoji>`
- L94: `<tg-emoji emoji-id="5426958067763804056">⏳</tg-emoji>`
- L95: `<tg-emoji emoji-id="5431895003821513760">🚫</tg-emoji>`
- L96: `<tg-emoji emoji-id="5409235172979672859">⚠️</tg-emoji>`
- L97: `<tg-emoji emoji-id="4904687665158292410">🗿</tg-emoji>`
- L98: `<tg-emoji emoji-id="5411134407517964108">💡</tg-emoji>`
- L99: `<tg-emoji emoji-id="5118861066981344121">✅</tg-emoji>`
- L100: `<tg-emoji emoji-id="5134183530313548836">🧪</tg-emoji>`
- L101: `<tg-emoji emoji-id="5368585403467048206">🪬</tg-emoji>`
- L102: `<tg-emoji emoji-id="5426900601101374618">🪩</tg-emoji>`
- L103: `<tg-emoji emoji-id="5217444336089714383">📂</tg-emoji>`
- L104: `<tg-emoji emoji-id="5253526631221307799">📤</tg-emoji>`
- L105: `<tg-emoji emoji-id="5253671358734281000">🛡</tg-emoji>`
- L106: `<tg-emoji emoji-id="5404521025465518254">😇</tg-emoji>`
- L107: `<tg-emoji emoji-id="5465154440287757794">🤓</tg-emoji>`
- L108: `<tg-emoji emoji-id="5370947515220761242">🌩</tg-emoji>`
- L109: `<tg-emoji emoji-id="5893368370530621889">🔜</tg-emoji>`
- L110: `<tg-emoji emoji-id="5332600281970517875">🔄</tg-emoji>`
- L111: `<tg-emoji emoji-id="5469785308386041323">⬇️</tg-emoji>`
- L112: `<tg-emoji emoji-id="5429428837895141860">🫨</tg-emoji>`
- L113: `<tg-emoji emoji-id="5332630862137685609">💖</tg-emoji>`
- L114: `<tg-emoji emoji-id="5359785904535774578">💼</tg-emoji>`
- L115: `<tg-emoji emoji-id="5372981976804366741">🤖</tg-emoji>`
- L116: `<tg-emoji emoji-id="5326015457155620929">🧳</tg-emoji>`
- L117: `<tg-emoji emoji-id="5411527152212411235">🔗</tg-emoji>`
- L250: `<tg-emoji emoji-id="5470015630302287916">🔮</tg-emoji><tg-emoji emoji-id="5469945764069280010">🔮</tg-emoji><tg-emoji emoji-id="5469943045354984820">🔮</tg-emoji><tg-emoji emoji-id="5469879466954098867">🔮</tg-emoji>`
- L346: `<tg-emoji emoji-id=`
- L348: `<tg-emoji`
- L357: `<tg-emoji[^>]*>.*?</tg-emoji>`
- L440: `<blockquote><tg-emoji emoji-id="5411527152212411235">🔗</tg-emoji> Source link {…}</blockquote>`
- L443: `<blockquote><tg-emoji emoji-id="5411527152212411235">🔗</tg-emoji> Source link {…}</blockquote>`
- L542: `<code>{…}</code>`
- L547: `{…}\n<blockquote>{…}</blockquote>\n<blockquote>{…}</blockquote>`
- L731: `<code>{…}</code>`
- L1470: `\n\n⚠️ <b>Command conflicts ({…}):</b>\n`
- L1474: `<code>{…}</code> - registered by <code>{…}</code>\n`
- L1737: `<code>{…}{…}</code>`
- L1756: `{…} <code>@{…} {…}</code>`
- L1758: ` - <b>{…}</b>`
- L1761: `<code>@{…} {…}</code>`
- L1773: `{…} <code>@{…} {…}</code> - <b>{…}</b>\n`
- L1776: `{…} <code>@{…} {…}</code>\n`
- L1880: `\n<blockquote>{…} <i>{…}</i></blockquote>`
- L1885: `\n<blockquote>{…} <i>{…}</i></blockquote>`
- L1979: `{…} <b>Archive extraction failed:</b> {…}`
- L2150: `{…} <b>Failed to load module:</b> {…}`
- L2162: `{…} <b>System module conflict:</b> {…}`
- L2193: `{…} <b>Failed to load module:</b> {…}`
- L2257: `{…} <b>Archive install error:</b> {…}`
- L2768: `<b>{…}</b>: {…}`
- L2785: `<br>`
- L2792: `\n<blockquote expandable>{…}</blockquote>`
- L3005: `<code>{…}</code>`
- L3013: `<blockquote>{…}</blockquote>`
- L3017: `\n{…} <b>`
- L3029: `<blockquote>`
- L3442: `<code>{…}{…}</code>`
- L3490: `{…} <b>{…}</b>`
- L3515: `{…} <b>{…}</b>`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×14, `<blockquote`×9, `expandable`×1, `<tg-emoji`×38, `style\s*=\s*"primary"`×11, `style\s*=\s*"success"`×3, `rich`×6, `Button\.inline`×11, `event\.answer\(`×4, `alert\s*=\s*True`×3

## `config.py` (4555 строк)

### Мета

- Класса модуля с `name/version/author/description` нет — регистрация через `register(kernel)` (см. команды ниже).

### Эмодзи-словарь `CUSTOM_EMOJI` (L115, 28 шт.)

`📁`→`<tg-emoji emoji-id="5433653135799228968">📁</tg-emoji>`, `📝`→`<tg-emoji emoji-id="5334882760735598374">📝</tg-emoji>`, `📚`→`<tg-emoji emoji-id="5373098009640836781">📚</tg-emoji>`, `📖`→`<tg-emoji emoji-id="5226512880362332956">📖</tg-emoji>`, `💼`→`<tg-emoji emoji-id="5359785904535774578">💼</tg-emoji>`, `🖨`→`<tg-emoji emoji-id="5386494631112353009">🖨</tg-emoji>`, `☑️`→`<tg-emoji emoji-id="5454096630372379732">☑️</tg-emoji>`, `➕`→`<tg-emoji emoji-id="5226945370684140473">➕</tg-emoji>`, `➖`→`<tg-emoji emoji-id="5229113891081956317">➖</tg-emoji>`, `💬`→`<tg-emoji emoji-id="5465300082628763143">💬</tg-emoji>`, `🗯`→`<tg-emoji emoji-id="5465132703458270101">🗯</tg-emoji>`, `✏️`→`<tg-emoji emoji-id="5334673106202010226">✏️</tg-emoji>`, `🧊`→`<tg-emoji emoji-id="5404728536810398694">🧊</tg-emoji>`, `❄️`→`<tg-emoji emoji-id="5431895003821513760">❄️</tg-emoji>`, `📎`→`<tg-emoji emoji-id="5377844313575150051">📎</tg-emoji>`, `🗳`→`<tg-emoji emoji-id="5359741159566484212">🗳</tg-emoji>`, `🗂`→`<tg-emoji emoji-id="5431736674147114227">🗂</tg-emoji>`, `📰`→`<tg-emoji emoji-id="5433982607035474385">📰</tg-emoji>`, `🔍`→`<tg-emoji emoji-id="5429283852684124412">🔍</tg-emoji>`, `📋`→`<tg-emoji emoji-id="5431736674147114227">📋</tg-emoji>`, `⚙️`→`<tg-emoji emoji-id="5332654441508119011">⚙️</tg-emoji>`, `🔢`→`<tg-emoji emoji-id="5465154440287757794">🔢</tg-emoji>`, `🔙`→`<tg-emoji emoji-id="5332600281970517875">🔙</tg-emoji>`, `✅`→`<tg-emoji emoji-id="5118861066981344121">✅</tg-emoji>`, `❌`→`<tg-emoji emoji-id="5370843963559254781">❌</tg-emoji>`, `🔄`→`<tg-emoji emoji-id="5332600281970517875">🔄</tg-emoji>`, `🧩`→`<tg-emoji emoji-id="5359785904535774578">🧩</tg-emoji>`, `🔧`→`<tg-emoji emoji-id="5332654441508119011">🔧</tg-emoji>`

### Эмодзи-словарь `USER_EMOJI` (L146, 5 шт.)

Словарь user-id → premium-emoji-id; сами ID в этот файл не вынесены.

### Эмодзи-словарь `TYPE_EMOJIS` (L159, 8 шт.)

`str`→`📝`, `int`→`🔢`, `float`→`🔢`, `bool`→`☑️`, `list`→`📚`, `dict`→`🗂`, `NoneType`→`🗳`, `hidden`→`🔒`

### Команды (4)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 3891 | `@command` | `cfg` | `cfg_handler` | [module] [key] \| -k/--kernel [key] - open config menu | [мoдyль] [ключ] \| -k/--kernel [ключ] - мeню кoнфигypaции | doc_uk=[модуль] [ключ] \| -k/--kernel [ключ] - меню конфігурації |
| 3937 | `@command` | `config` | `config_handler` | [module] [key] - Heroku-compatible module config alias | [мoдyль] [ключ] - Heroku-coвмecтимый aлиac кoнфигa мoдyлeй | doc_uk=[модуль] [ключ] - Heroku-сумісний аліас конфіга модулів |
| 3949 | `@command` | `fcfg` | `fcfg_handler` | <module> <key> <value> \| -m/--module <module> <key> <value> \| -k/--kernel <key> <value> | <мoдyль> <ключ> <знaчeниe> \| -m/--module <мoдyль> <ключ> <знaчeниe> \| -k/--kernel <ключ> <знaчeниe> | doc_uk=<модуль> <ключ> <значення> \| -m/--module <модуль> <ключ> <значення> \| -k/--kernel <ключ> <значення> |
| 4506 | `@command` | `fconfig` | `fconfig_handler` | <module> <key> <value> - Heroku-compatible flat module config alias | <мoдyль> <ключ> <знaчeниe> - Heroku-coвмecтимый aлиac fcfg | doc_uk=<модуль> <ключ> <значення> - Heroku-сумісний аліас fcfg |

### Inline/callback-хендлеры (20)

- L4518 `register_inline_handler`: `kernel.register_inline_handler("cfg", config_menu_handler)`
- L4519 `register_inline_handler`: `kernel.register_inline_handler("config_kernel", config_kernel_handler)`
- L4520 `register_inline_handler`: `kernel.register_inline_handler("config_modules", config_modules_handler)`
- L4521 `register_inline_handler`: `kernel.register_inline_handler("fcfg", fcfg_inline_handler)`
- L4523 `register_callback_handler`: `kernel.register_callback_handler("config_menu", config_callback_handler)`
- L4524 `register_callback_handler`: `kernel.register_callback_handler("config_kernel_page_", config_callback_handler)`
- L4525 `register_callback_handler`: `kernel.register_callback_handler("config_modules_page_", config_callback_handler)`
- L4526 `register_callback_handler`: `kernel.register_callback_handler("config_modules_filter_", config_callback_handler)`
- L4527 `register_callback_handler`: `kernel.register_callback_handler("module_select_", config_callback_handler)`
- L4528 `register_callback_handler`: `kernel.register_callback_handler("module_cfg_page_", config_callback_handler)`
- L4529 `register_callback_handler`: `kernel.register_callback_handler("module_cfg_view_", config_callback_handler)`
- L4530 `register_callback_handler`: `kernel.register_callback_handler("cfg_modules_bool_", config_callback_handler)`
- L4531 `register_callback_handler`: `kernel.register_callback_handler("cfg_view_", config_callback_handler)`
- L4532 `register_callback_handler`: `kernel.register_callback_handler("cfg_bool_toggle_", config_callback_handler)`
- L4533 `register_callback_handler`: `kernel.register_callback_handler("cfg_delete_", config_callback_handler)`
- L4534 `register_callback_handler`: `kernel.register_callback_handler("cfg_reveal_", config_callback_handler)`
- L4535 `register_callback_handler`: `kernel.register_callback_handler("cfg_module_reveal_", config_callback_handler)`
- L4536 `register_callback_handler`: `kernel.register_callback_handler("cfg_module_choice_", config_callback_handler)`
- L4537 `register_callback_handler`: `kernel.register_callback_handler("cfg_module_reset_", config_callback_handler)`
- L4538 `register_callback_handler`: `kernel.register_callback_handler("cfg_close", config_callback_handler)`

### Кнопки `Button.*` (93 вызовов; style: {'success': 6, 'danger': 28, 'primary': 19, None: 40})

- L661 `Button.switch_inline` style=`success`: `Button.switch_inline( text=t("btn_list_add"), query=f"{pfx} list add {key_id} ", same_peer=True, style="success", )`
- L669 `Button.switch_inline` style=`danger`: `Button.switch_inline( text=t("btn_list_del"), query=f"{pfx} list del {key_id}", same_peer=True, style="danger", )`
- L677 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_list_set"), query=f"{pfx} list set {key_id} ", same_peer=True, style="primary", )`
- L688 `Button.switch_inline` style=`success`: `Button.switch_inline( text=t("btn_dict_add"), query=f"{pfx} dict add {key_id} ", same_peer=True, style="success", )`
- L696 `Button.switch_inline` style=`danger`: `Button.switch_inline( text=t("btn_dict_del"), query=f"{pfx} dict del {key_id}", same_peer=True, style="danger", )`
- L704 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_dict_set"), query=f"{pfx} dict set {key_id} ", same_peer=True, style="primary", )`
- L718 `Button.switch_inline` style=`success`: `Button.switch_inline( text=t("btn_list_add"), query=f"fcfg list add {key_id} ", same_peer=True, style="success", )`
- L726 `Button.switch_inline` style=`danger`: `Button.switch_inline( text=t("btn_list_del"), query=f"fcfg list del {key_id}", same_peer=True, style="danger", )`
- L734 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_list_set"), query=f"fcfg list set {key_id} ", same_peer=True, style="primary", )`
- L745 `Button.switch_inline` style=`success`: `Button.switch_inline( text=t("btn_dict_add"), query=f"fcfg dict add {key_id} ", same_peer=True, style="success", )`
- L753 `Button.switch_inline` style=`danger`: `Button.switch_inline( text=t("btn_dict_del"), query=f"fcfg dict del {key_id}", same_peer=True, style="danger", )`
- L761 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_dict_set"), query=f"fcfg dict set {key_id} ", same_peer=True, style="primary", )`
- L853 `Button.inline`: `Button.inline(display_key, data=f"cfg_view_{key_id}".encode())`
- L862 `Button.inline`: `Button.inline( t("btn_back"), data=f"config_kernel_page_{page - 1}".encode() )`
- L868 `Button.inline`: `Button.inline( t("btn_next"), data=f"config_kernel_page_{page + 1}".encode() )`
- L872 `Button.inline`: `Button.inline(t("btn_menu"), data=b"config_menu")`
- L876 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L894 `Button.inline`: `Button.inline( label, data=f"config_modules_filter_{f_val}".encode(), )`
- L906 `Button.inline`: `Button.inline(display_name, data=f"module_select_{key_id}".encode())`
- L916 `Button.inline`: `Button.inline( t("btn_back"), data=f"config_modules_page_{page - 1}".encode() )`
- L922 `Button.inline`: `Button.inline( t("btn_next"), data=f"config_modules_page_{page + 1}".encode() )`
- L926 `Button.inline`: `Button.inline(t("btn_menu"), data=b"config_menu")`
- L930 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L957 `Button.inline`: `Button.inline( display_key, data=f"module_cfg_view_{key_id}".encode() )`
- L967 `Button.url`: `Button.url(display_key, url)`
- L975 `Button.inline`: `Button.inline(display_key, data=f"module_cfg_view_{key_id}".encode())`
- L987 `Button.inline`: `Button.inline( t("btn_back"), data=f"module_cfg_page_nav_{nav_id}".encode(), )`
- L996 `Button.inline`: `Button.inline( t("btn_next"), data=f"module_cfg_page_nav_{nav_id}".encode(), )`
- L1002 `Button.inline`: `Button.inline(t("btn_modules"), data=b"config_modules_page_0")`
- L1007 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1038 `Button.inline`: `Button.inline( display_key, data=f"module_cfg_view_{key_id}".encode() )`
- L1048 `Button.url`: `Button.url(display_key, url)`
- L1058 `Button.inline`: `Button.inline(display_key, data=f"module_cfg_view_{key_id}".encode())`
- L1068 `Button.inline`: `Button.inline( t("btn_back_simple"), data=_make_back_data(module_name, page, parent_group_key), )`
- L1074 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1114 `Button.inline`: `Button.inline( t("btn_back_simple"), data=_make_back_data(module_name, page, parent_group_key), )`
- L1120 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1135 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1140 `Button.inline`: `Button.inline( t("btn_back_simple"), data=_make_back_data(module_name, page, parent_group_key), )`
- L1145 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1176 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1279 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1293 `Button.inline`: `Button.inline( toggle_text, data=f"cfg_bool_toggle_{key_id}".encode(), style=toggle_style, )`
- L1306 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_edit"), query=f"fcfg set {key_id} ", same_peer=True, style="primary", )`
- L1321 `Button.inline` style=`danger`: `Button.inline( t("btn_delete"), data=f"cfg_delete_{key_id}".encode(), style="danger", )`
- L1331 `Button.inline` style=`primary`: `Button.inline( t("btn_reveal"), data=f"cfg_reveal_{key_id}".encode(), style="primary", )`
- L1339 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1383 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1433 `Button.inline` style=`primary`: `Button.inline( t("btn_kernel_config"), data=b"config_kernel_page_0", style="primary", )`
- L1438 `Button.inline` style=`primary`: `Button.inline( t("btn_modules_config"), data=b"config_modules_page_0", style="primary", )`
- L1444 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L1829 `Button.inline`: `Button.inline( toggle_text, data=f"cfg_modules_bool_{bool_id}".encode(), style=toggle_style, )`
- L1847 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_edit"), query=f"fcfg module {module_name} set {key_id} ", same_peer=True, style="primary", )`
- L1882 `Button.inline`: `Button.inline( btn_text, data=f"cfg_module_choice_{choice_id}-{i}".encode(), )`
- L1916 `Button.inline` style=`primary`: `Button.inline( t("btn_reveal"), data=f"cfg_module_reveal_{key_id}".encode(), style="primary", )`
- L1931 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_edit"), query=f"fcfg module {module_name} set {key_id} ", same_peer=True, style="primary", )`
- L1960 `Button.inline` style=`danger`: `Button.inline( t("btn_reset_default"), data=f"cfg_module_reset_{reset_id}".encode(), style="danger", )`
- L1971 `Button.inline`: `Button.inline( t("btn_back_simple"), data=_make_back_data(module_name, page, parent_group_key), )`
- L1975 `Button.inline`: `Button.inline("🔄", data=f"module_cfg_view_{key_id}".encode())`
- L1978 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L2549 `Button.inline`: `Button.inline("🔙", data=back_data)`
- L2829 `Button.inline`: `Button.inline( "🔙", data=( f"module_cfg_view_{key_id}".encode() if is_module_scope else f"cfg_view_{key_id}".encode() ), )`
- L3188 `Button.inline` style=`primary`: `Button.inline( t("btn_kernel_config"), data=b"config_kernel_page_0", style="primary", )`
- L3193 `Button.inline` style=`primary`: `Button.inline( t("btn_modules_config"), data=b"config_modules_page_0", style="primary", )`
- L3199 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L3421 `Button.inline`: `Button.inline( t("toggle_false") if value else t("toggle_true"), data=f"cfg_bool_toggle_{key_id}".encode(), style=toggle_style, )`
- L3433 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_edit"), query=f"fcfg set {key_id} ", same_peer=True, style="primary", )`
- L3447 `Button.inline` style=`danger`: `Button.inline( t("btn_delete"), data=f"cfg_delete_{key_id}".encode(), style="danger", )`
- L3457 `Button.inline` style=`primary`: `Button.inline( t("btn_reveal"), data=f"cfg_reveal_{key_id}".encode(), style="primary", )`
- L3467 `Button.inline`: `Button.inline( t("btn_back_simple"), data=f"config_kernel_page_{page}".encode(), )`
- L3471 `Button.inline`: `Button.inline("🔄", data=f"cfg_view_{key_id}".encode())`
- L3475 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L3514 `Button.inline`: `Button.inline( toggle_text, data=f"cfg_bool_toggle_{key_id}".encode(), style=toggle_style, )`
- L3521 `Button.inline` style=`danger`: `Button.inline( t("btn_delete"), data=f"cfg_delete_{key_id}".encode(), style="danger", )`
- L3528 `Button.inline`: `Button.inline( t("btn_back_simple"), data=f"config_kernel_page_{page}".encode(), )`
- L3590 `Button.inline`: `Button.inline( toggle_text, data=f"cfg_bool_toggle_{key_id}".encode() )`
- L3600 `Button.switch_inline` style=`primary`: `Button.switch_inline( t("btn_edit"), query=f"fcfg set {key_id} ", style="primary", )`
- L3611 `Button.switch_inline` style=`success`: `Button.switch_inline( text=t("btn_list_add"), query=f"fcfg list add {key_id} ", same_peer=True, style="success", )`
- L3621 `Button.switch_inline` style=`danger`: `Button.switch_inline( text=t("btn_list_del"), query=f"fcfg list del {key_id}", same_peer=True, style="danger", )`
- L3631 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_list_set"), query=f"fcfg list set {key_id} ", same_peer=True, style="primary", )`
- L3643 `Button.switch_inline` style=`success`: `Button.switch_inline( text=t("btn_dict_add"), query=f"fcfg dict add {key_id} ", same_peer=True, style="success", )`
- L3653 `Button.switch_inline` style=`danger`: `Button.switch_inline( text=t("btn_dict_del"), query=f"fcfg dict del {key_id}", same_peer=True, style="danger", )`
- L3663 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_dict_set"), query=f"fcfg dict set {key_id} ", same_peer=True, style="primary", )`
- L3674 `Button.inline` style=`danger`: `Button.inline( t("btn_delete"), data=f"cfg_delete_{key_id}".encode(), style="danger", )`
- L3683 `Button.inline`: `Button.inline( t("btn_back_simple"), data=f"config_kernel_page_{page}".encode() )`
- L3686 `Button.inline`: `Button.inline("🔄", data=f"cfg_reveal_{key_id}".encode())`
- L3691 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L3780 `Button.inline`: `Button.inline( toggle_text, data=f"cfg_modules_bool_{bool_id}".encode(), style=toggle_style, )`
- L3791 `Button.switch_inline` style=`primary`: `Button.switch_inline( text=t("btn_edit"), query=f"fcfg module {module_name} set {key_id} ", same_peer=True, style="primary", )`
- L3809 `Button.inline`: `Button.inline( t("btn_back_simple"), data=_make_back_data(module_name, page, parent_group_key), )`
- L3813 `Button.inline`: `Button.inline( "🔄", data=f"cfg_module_reveal_{key_id}".encode() )`
- L3819 `Button.inline` style=`danger`: `Button.inline("❌ Close", data=b"cfg_close", style="danger")`
- L3846 `Button.inline`: `Button.inline(" ", data=callback_data)`

### Ключи текстов `strings/lang/t/s[...]` (80 уникальных, значения — во внешних Strings, в этом файле их нет)

`add_success`×1(L4262), `btn_back`×3(L863), `btn_back_simple`×8(L1069), `btn_delete`×4(L1322), `btn_dict_add`×3(L689), `btn_dict_del`×3(L697), `btn_dict_set`×3(L705), `btn_edit`×6(L1848), `btn_kernel_config`×2(L1434), `btn_list_add`×3(L662), `btn_list_del`×3(L670), `btn_list_set`×3(L678), `btn_menu`×2(L872), `btn_modules`×1(L1002), `btn_modules_config`×2(L1439), `btn_next`×3(L869), `btn_reset_default`×1(L1961), `btn_reveal`×3(L1917), `cfg_choices`×1(L1792), `cfg_len_both`×1(L1807), `cfg_len_max`×1(L1811), `cfg_len_min`×1(L1809), `cfg_placeholders_title`×1(L1785), `cfg_range_both`×1(L1798), `cfg_range_max`×1(L1802), `cfg_range_min`×1(L1800), `cfg_type_bool`×1(L1813), `changed_to`×3(L2116), `config_menu_text`×2(L1429), `delete_module_success`×1(L4192), `delete_success`×1(L4218), `dict_add_confirm`×3(L2272), `dict_empty`×2(L2338), `dict_module_success`×1(L4348), `dict_remove_confirm`×2(L2367), `dict_set_confirm`×3(L2481), `dict_success`×1(L4375), `error`×5(L1621), `expired`×10(L830), `fcfg_confirm_expired`×1(L2519), `fcfg_confirm_success`×1(L2649), `fcfg_inline_id_not_found`×3(L2939), `fcfg_inline_protected`×2(L2956), `fcfg_inline_usage`×4(L2876), `fcfg_module_update`×1(L2820), `fcfg_module_usage`×1(L3991), `fcfg_usage`×1(L3962), `filter_all`×1(L884), `filter_core`×1(L885), `filter_user`×1(L886), `invalid_format`×4(L3274), `invalid_type`×1(L835), `kernel_config_title`×1(L1469), `key_deleted`×1(L3557), `key_exists`×1(L4253), `key_not_found`×2(L1277), `key_view`×3(L817), `list_add_confirm`×3(L2225), `list_empty`×4(L2377), `list_module_success`×1(L4468), `list_remove_confirm`×3(L2326), `list_set_confirm`×3(L2430), `list_success`×1(L4494), `module_config_title`×2(L1408), `modules_config_title`×1(L1486), `no_config`×3(L3864), `no_default`×1(L3174), `not_boolean`×4(L2078), `not_dict`×3(L4368), `not_enough_args`×8(L3978), `not_found`×14(L839), `not_found_in_module`×8(L3877), `not_list`×3(L4487), `not_module_config`×1(L3176), `protected_key`×2(L4144), `reset_success`×1(L3172), `set_module_success`×1(L4127), `set_success`×1(L4161), `toggle_false`×6(L1819), `toggle_true`×6(L1819)

### Хардкод HTML-текстов в файле (71 строк с разметкой; f-строки показаны с `{…}`)

- L116: `<tg-emoji emoji-id="5433653135799228968">📁</tg-emoji>`
- L117: `<tg-emoji emoji-id="5334882760735598374">📝</tg-emoji>`
- L118: `<tg-emoji emoji-id="5373098009640836781">📚</tg-emoji>`
- L119: `<tg-emoji emoji-id="5226512880362332956">📖</tg-emoji>`
- L120: `<tg-emoji emoji-id="5359785904535774578">💼</tg-emoji>`
- L121: `<tg-emoji emoji-id="5386494631112353009">🖨</tg-emoji>`
- L122: `<tg-emoji emoji-id="5454096630372379732">☑️</tg-emoji>`
- L123: `<tg-emoji emoji-id="5226945370684140473">➕</tg-emoji>`
- L124: `<tg-emoji emoji-id="5229113891081956317">➖</tg-emoji>`
- L125: `<tg-emoji emoji-id="5465300082628763143">💬</tg-emoji>`
- L126: `<tg-emoji emoji-id="5465132703458270101">🗯</tg-emoji>`
- L127: `<tg-emoji emoji-id="5334673106202010226">✏️</tg-emoji>`
- L128: `<tg-emoji emoji-id="5404728536810398694">🧊</tg-emoji>`
- L129: `<tg-emoji emoji-id="5431895003821513760">❄️</tg-emoji>`
- L130: `<tg-emoji emoji-id="5377844313575150051">📎</tg-emoji>`
- L131: `<tg-emoji emoji-id="5359741159566484212">🗳</tg-emoji>`
- L132: `<tg-emoji emoji-id="5431736674147114227">🗂</tg-emoji>`
- L133: `<tg-emoji emoji-id="5433982607035474385">📰</tg-emoji>`
- L134: `<tg-emoji emoji-id="5429283852684124412">🔍</tg-emoji>`
- L135: `<tg-emoji emoji-id="5431736674147114227">📋</tg-emoji>`
- L136: `<tg-emoji emoji-id="5332654441508119011">⚙️</tg-emoji>`
- L137: `<tg-emoji emoji-id="5465154440287757794">🔢</tg-emoji>`
- L138: `<tg-emoji emoji-id="5332600281970517875">🔙</tg-emoji>`
- L139: `<tg-emoji emoji-id="5118861066981344121">✅</tg-emoji>`
- L140: `<tg-emoji emoji-id="5370843963559254781">❌</tg-emoji>`
- L141: `<tg-emoji emoji-id="5332600281970517875">🔄</tg-emoji>`
- L142: `<tg-emoji emoji-id="5359785904535774578">🧩</tg-emoji>`
- L143: `<tg-emoji emoji-id="5332654441508119011">🔧</tg-emoji>`
- L636: `<blockquote expandable>{…}</blockquote>`
- L800: `<pre>{…}</pre>`
- L803: `<code>null</code>`
- L806: `✖️ <code>false</code>`
- L810: `<code>{…}</code>`
- L814: `<code>{…}</code>`
- L1098: `{…} <b>{…}</b>`
- L1106: `\n\n{…} <blockquote expandable><i>{…}</i></blockquote>`
- L1107: ` <blockquote expandable><i>`
- L1132: `{…} <b>{…}</b>\n\n<blockquote>{…}</blockquote>`
- L1159: `{…} <b>{…}</b>\n\n<blockquote expandable>{…}</blockquote>`
- L1173: `{…} <b>{…}</b>\n\n<blockquote>{…}</blockquote>`
- L1191: `{…} <b>{…}</b>`
- L1199: `\n\n{…} <blockquote expandable><i>{…}</i></blockquote>`
- L1200: ` <blockquote expandable><i>`
- L1703: `<code>{…}</code>`
- L1706: `<pre>{…}</pre>`
- L1712: `<code>{…}</code> <i>(default)</i>`
- L1716: `<code>null</code>`
- L1718: `✖️ <code>False</code>`
- L1721: `<code>{…}</code>`
- L1725: `<code>{…}</code>`
- L1768: `\n\n{…} <blockquote expandable><i>{…}</i></blockquote>`
- L1785: `\n\n{…} <b>{…}</b>:\n<blockquote expandable><i>{…}</i></blockquote>`
- L1790: `<code>{…}</code>`
- L1792: `\n{…} <b>{…}</b>: {…}`
- L1798: `\n{…} <b>{…}</b>`
- L1800: `\n{…} <b>{…}</b>`
- L1802: `\n{…} <b>{…}</b>`
- L1807: `\n{…} <b>{…}</b>`
- L1809: `\n{…} <b>{…}</b>`
- L1811: `\n{…} <b>{…}</b>`
- L1813: `\n{…} <b>{…}</b>`
- L2128: `🎲 <strong><a href='tg://btn/{…}'>I send a request to the module...​</a></strong>`
- L2240: `❌ Укaжитe ключ и знaчeниe: fcfg dict add <key_id> <subkey> <value>`
- L2540: `{…} <b>Validation error</b>\n<blockquote><code>{…}.{…}</code></blockquote>\n<code>{…}</code>`
- L2541: `</code></blockquote>\n<code>`
- L3184: `<tg-emoji emoji-id="5404451992456156919">🧬</tg-emoji>`
- L3736: `<pre>{…}</pre>`
- L3741: `<code>null</code>`
- L3744: `✖️ <code>false</code>`
- L3748: `<code>{…}</code>`
- L3752: `<code>{…}</code>`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×75, `<blockquote`×9, `expandable`×6, `<tg-emoji`×29, `style\s*=\s*"primary"`×19, `style\s*=\s*"danger"`×36, `style\s*=\s*"success"`×6, `rich`×2, `Button\.url`×2, `Button\.inline`×67, `Button\.switch_inline`×24, `event\.answer\(`×107, `alert\s*=\s*True`×54

## `terminal.py` (2289 строк)

### Мета

- Класса модуля с `name/version/author/description` нет — регистрация через `register(kernel)` (см. команды ниже).

### Эмодзи-словарь `CUSTOM_EMOJI` (L37, 27 шт.)

`💻`→`<tg-emoji emoji-id="5472111548572900003">💻</tg-emoji>`, `📔`→`<tg-emoji emoji-id="5334882760735598374">📔</tg-emoji>`, `🧮`→`<tg-emoji emoji-id="5472404950673791399">🧮</tg-emoji>`, `🔎`→`<tg-emoji emoji-id="5377844313575150051">🔎</tg-emoji>`, `📕`→`<tg-emoji emoji-id="5433653135799228968">📕</tg-emoji>`, `📰`→`<tg-emoji emoji-id="5433982607035474385">📰</tg-emoji>`, `📚`→`<tg-emoji emoji-id="5373098009640836781">📚</tg-emoji>`, `⌨️`→`<tg-emoji emoji-id="5472111548572900003">⌨️</tg-emoji>`, `💼`→`<tg-emoji emoji-id="5359785904535774578">💼</tg-emoji>`, `🖨`→`<tg-emoji emoji-id="5386494631112353009">🖨</tg-emoji>`, `☑️`→`<tg-emoji emoji-id="5454096630372379732">☑️</tg-emoji>`, `➕`→`<tg-emoji emoji-id="5226945370684140473">➕</tg-emoji>`, `➖`→`<tg-emoji emoji-id="5229113891081956317">➖</tg-emoji>`, `💬`→`<tg-emoji emoji-id="5465300082628763143">💬</tg-emoji>`, `💭`→`<tg-emoji emoji-id="5465143921912846619">💭</tg-emoji>`, `🗯`→`<tg-emoji emoji-id="5465132703458270101">🗯</tg-emoji>`, `✏️`→`<tg-emoji emoji-id="5334673106202010226">✏️</tg-emoji>`, `🉐`→`<tg-emoji emoji-id="5470088387048266598">🉐</tg-emoji>`, `🢂`→`<tg-emoji emoji-id="5350813992732338949">🢂</tg-emoji>`, `🧊`→`<tg-emoji emoji-id="5404728536810398694">🧊</tg-emoji>`, `❄️`→`<tg-emoji emoji-id="5431895003821513760">❄️</tg-emoji>`, `🔔`→`<tg-emoji emoji-id="5413720894091851002">🔔</tg-emoji>`, `⚠️`→`<tg-emoji emoji-id="5453943626921666997">⚠️</tg-emoji>`, `✅`→`<tg-emoji emoji-id="5332762073388578651">✅</tg-emoji>`, `loading`→`<tg-emoji emoji-id="5310041868191407556">🔘</tg-emoji>`, `done`→`<tg-emoji emoji-id="5332533929020761310">☑️</tg-emoji>`, `done_error_code`→`<tg-emoji emoji-id="5330273431898318607">😖</tg-emoji>`

### Команды (5)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 2075 | `@command` | `t` | `terminal_handler` | [@N] [-b] [command] execute shell command (optional slot @1-@N, -b = background) | [@N] [-b] [кoмaндa] выпoлнить shell кoмaндy (cлoт @1-@N, -b — в фoнe) | doc_uk=[@N] [-b] [команда] виконати shell-команду (слот @1-@N, -b — у фоні) |
| 2131 | `@guest_command` | `t` | `guest_cmd_t` | [@N] [command] execute shell command (optional slot @1-@N) | [@N] [кoмaндa] выпoлнить shell кoмaндy (cлoт @1-@N нeoбязaтeлeн) | doc_uk=[@N] [команда] виконати shell-команду (необов’язковий слот @1-@N) |
| 2183 | `@command` | `iterm` | `iterm_handler` | [...] invoke `@bot t ...` in guest mode (runs via the inline bot) | [...] вызвaть `@bot t ...` в guest-peжимe (выпoлняeт inline-бoт) | alias=it; doc_uk=[...] викликати `@bot t ...` у guest-режимі (виконує inline-бот) |
| 2227 | `@command` | `tkill` | `terminal_kill_handler` | [@N\|@all] stop running terminal command(s) | [@N\|@all] ocтaнoвить выпoлняeмyю кoмaндy тepминaлa | doc_uk=[@N\|@all] зупинити запущені команди термінала |
| 2240 | `@command` | `ti` | `terminal_input_handler` | [@N] <text> send text to stdin of a running command | [@N] <тeкcт> oтпpaвить тeкcт в stdin зaпyщeннoй кoмaнды | doc_uk=[@N] <текст> надіслати текст у stdin запущеної команди |

### Кнопки `Button.*` (4 вызовов; style: {None: 4})

- L595 `make_cb_button`: `make_cb_button( kernel, f"🛑 {lang['stop_button']}", self._on_exit_button, args=[chat_id, slot], ttl=_INPUT_KEY_TTL, token=state["exit"], )`
- L604 `Button.switch_inline`: `Button.switch_inline( f"⏭ {lang['next_command_button']}", query=f"{self.next_form_id} {state['next']} ", same_peer=True, )`
- L612 `Button.switch_inline`: `Button.switch_inline( f"✏️ {lang['input_button']}", query=f"{self.input_form_id} {state['stdin']} ", same_peer=True, )`
- L1488 `make_cb_button`: `make_cb_button( kernel, lang["stop_button"], self._on_exit_button, args=[chat_id, slot], ttl=_INPUT_KEY_TTL, )`

### ConfigValue — видимы в cfg-меню (26)

- L269: `ConfigValue( "update_interval", 3, description=lambda: lang["config_update_interval"], validator=Integer(min=1, max=30), )`
- L275: `ConfigValue( "shell", "bash", description=lambda: "Shell to use for command execution", validator=Choice(choices=["zsh", "sh", "fish", "dash", "bash", "custom"]), )`
- L281: `ConfigValue( "filter_proxychains", True, description=lambda: "Filter [proxychains] noise from stdout/stderr output", validator=Boolean(), )`
- L287: `ConfigValue( "custom_shell", "", description=lambda: "Custom shell path (used when shell=custom)", validator=String(), )`
- L293: `ConfigValue( "args", "-c", description=lambda: "Shell arguments (default: -c)", validator=String(), )`
- L300: `ConfigValue( "filter_ansi", True, description=lambda: "Strip ANSI escape codes from output", validator=Boolean(), )`
- L306: `ConfigValue( "filter_pattern", "", description=lambda: "Custom regex: remove lines matching this pattern", validator=String(), )`
- L312: `ConfigValue( "strip_trailing_whitespace", False, description=lambda: "Strip trailing whitespace from each output line", validator=Boolean(), )`
- L318: `ConfigValue( "max_lines", 0, description=lambda: "Truncate output to last N lines (0 = disabled, uses byte limit)", validator=Integer(min=0), )`
- L324: `ConfigValue( "tail_lines", 0, description=lambda: "Show only last N lines in output (0 = disabled)", validator=Integer(min=0), )`
- L331: `ConfigValue( "timeout", 0, description=lambda: "Auto-kill process after N seconds (0 = disabled)", validator=Integer(min=0), )`
- L337: `ConfigValue( "cwd", "", description=lambda: "Working directory for command (empty = bot's cwd)", validator=String(), )`
- L343: `ConfigValue( "env_extra", "", description=lambda: "Extra env vars: KEY=VAL KEY2=VAL2 (space-separated)", validator=String(), )`
- L349: `ConfigValue( "stdin_eof", False, description=lambda: "Close stdin immediately after process start", validator=Boolean(), )`
- L356: `ConfigValue( "show_stderr_inline", False, description=lambda: "Merge stderr into stdout in order of arrival", validator=Boolean(), )`
- L362: `ConfigValue( "show_pid", False, description=lambda: "Show process PID in command footer", validator=Boolean(), )`
- L368: `ConfigValue( "compact_mode", False, description=lambda: "Hide shell/elapsed footer during execution, show on completion", validator=Boolean(), )`
- L375: `ConfigValue( "min_edit_interval", 1.0, description=lambda: "Minimum interval between message edits (seconds)", validator=Float(), )`
- L381: `ConfigValue( "edit_on_newline_only", False, description=lambda: "Only edit message when newline arrives in output", validator=Boolean(), )`
- L387: `ConfigValue( "rich_mode", False, description=lambda: "Show commands as a Rich HTML card", validator=Boolean(), )`
- L393: `ConfigValue( "rich_direct", False, description=lambda: "Premium: turn your own message into the finished card (no inline bot)", validator=Boolean(), )`
- L399: `ConfigValue( "rich_big_output", False, description=lambda: "Rich: up to 12000 chars of output in the card (off: 2000)", validator=Boolean(), )`
- L405: `ConfigValue( "error_pills", False, description=lambda: "Count errors/warnings, red stderr label (rich and plain)", validator=Boolean(), )`
- L411: `ConfigValue( "copy_buttons", False, description=lambda: "Rich: copy buttons under the finished card", validator=Boolean(), )`
- L417: `ConfigValue( "output_file", False, description=lambda: "Send the whole output as a file when the message had to cut it", validator=Boolean(), )`
- L423: `ConfigValue( "background", False, description=lambda: "Enable `Mt -b cmd`: run in background, notify when done", validator=Boolean(), )`

### Ключи текстов `strings/lang/t/s[...]` (29 уникальных, значения — во внешних Strings, в этом файле их нет)

`already_completed`×2(L2011), `bg_started`×2(L1370), `command_already_running`×1(L856), `command_not_specified`×3(L2089), `command_stopped`×3(L647), `config_update_interval`×1(L272), `copy_cmd`×1(L1389), `copy_out`×1(L1391), `done`×1(L1856), `empty`×1(L699), `errors`×2(L756), `executing`×1(L960), `exit_code`×1(L742), `failed`×1(L1856), `file`×1(L1399), `input_button`×1(L613), `iterm_no_bot`×2(L2201), `killed`×1(L1334), `launch_error`×1(L981), `lines`×1(L1324), `loading`×3(L744), `next_command_button`×1(L605), `no_running_commands`×3(L2001), `seconds`×3(L1857), `stop_button`×2(L1490), `stop_error`×1(L2053), `system_command`×2(L761), `to_terminal`×2(L1904), `warnings`×2(L758)

### Хардкод HTML-текстов в файле (83 строк с разметкой; f-строки показаны с `{…}`)

- L38: `<tg-emoji emoji-id="5472111548572900003">💻</tg-emoji>`
- L39: `<tg-emoji emoji-id="5334882760735598374">📔</tg-emoji>`
- L40: `<tg-emoji emoji-id="5472404950673791399">🧮</tg-emoji>`
- L41: `<tg-emoji emoji-id="5377844313575150051">🔎</tg-emoji>`
- L42: `<tg-emoji emoji-id="5433653135799228968">📕</tg-emoji>`
- L43: `<tg-emoji emoji-id="5433982607035474385">📰</tg-emoji>`
- L44: `<tg-emoji emoji-id="5373098009640836781">📚</tg-emoji>`
- L45: `<tg-emoji emoji-id="5472111548572900003">⌨️</tg-emoji>`
- L46: `<tg-emoji emoji-id="5359785904535774578">💼</tg-emoji>`
- L47: `<tg-emoji emoji-id="5386494631112353009">🖨</tg-emoji>`
- L48: `<tg-emoji emoji-id="5454096630372379732">☑️</tg-emoji>`
- L49: `<tg-emoji emoji-id="5226945370684140473">➕</tg-emoji>`
- L50: `<tg-emoji emoji-id="5229113891081956317">➖</tg-emoji>`
- L51: `<tg-emoji emoji-id="5465300082628763143">💬</tg-emoji>`
- L52: `<tg-emoji emoji-id="5465143921912846619">💭</tg-emoji>`
- L53: `<tg-emoji emoji-id="5465132703458270101">🗯</tg-emoji>`
- L54: `<tg-emoji emoji-id="5334673106202010226">✏️</tg-emoji>`
- L55: `<tg-emoji emoji-id="5470088387048266598">🉐</tg-emoji>`
- L56: `<tg-emoji emoji-id="5350813992732338949">🢂</tg-emoji>`
- L57: `<tg-emoji emoji-id="5404728536810398694">🧊</tg-emoji>`
- L58: `<tg-emoji emoji-id="5431895003821513760">❄️</tg-emoji>`
- L59: `<tg-emoji emoji-id="5413720894091851002">🔔</tg-emoji>`
- L60: `<tg-emoji emoji-id="5453943626921666997">⚠️</tg-emoji>`
- L61: `<tg-emoji emoji-id="5332762073388578651">✅</tg-emoji>`
- L62: `<tg-emoji emoji-id="5310041868191407556">🔘</tg-emoji>`
- L63: `<tg-emoji emoji-id="5332533929020761310">☑️</tg-emoji>`
- L64: `<tg-emoji emoji-id="5330273431898318607">😖</tg-emoji>`
- L157: `<tg-emoji\b[^>]*>(.*?)</tg-emoji>`
- L725: `<pre><code>{…}</code></pre>`
- L729: `\n<b>stderr</b>{…}`
- L735: ` › <code>@{…}</code>`
- L738: `{…} <code>{…} {…}</code>`
- L742: `{…} <b>{…}</b> <code>{…}</code>`
- L745: `{…} <code>{…}</code>`
- L747: `<b>PID</b> <code>{…}</code>`
- L756: `❗ <b>{…} {…}</b>`
- L761: `<b>{…} {…}</b> {…}\n<blockquote><code>{…}</code></blockquote>\n<b>{…}</b>\n{…}`
- L762: `</code></blockquote>\n<b>`
- L767: `<blockquote>{…}</blockquote>`
- L856: `{…} <i>{…}{…}</i>`
- L955: ` <code>@{…}</code>`
- L958: `{…} <i>{…}</i>{…} <blockquote><code>{…}</code></blockquote>\n{…} <i>{…}</i>`
- L960: ` <i>`
- L981: `{…} <i>{…}</i> <code>{…}</code>`
- L1290: `<code>{…}</code>`
- L1292: `<tg-button type="disabled"{…}>{…}</tg-button>`
- L1304: `<pre>{…}</pre>`
- L1308: `<pre>{…}</pre>`
- L1310: `<details><summary><b>{…}</b> ({…})</summary><pre>{…}</pre></details>`
- L1320: `<pre>{…}</pre>`
- L1323: `<details{…}><summary>{…} {…}</summary><pre>{…}</pre></details>`
- L1324: `</summary><pre>`
- L1347: `<pre><code class="language-bash">$ {…}</code></pre>`
- L1351: `<details><summary><b>command</b></summary>{…}</details>`
- L1353: `<blockquote>{…}</blockquote>`
- L1360: `<p><b>stderr</b></p>`
- L1385: `<tg-button type="copy_text" style="link" text="{…}">{…}</tg-button>`
- L1562: `Premium: turn our own command message into the rich card.\n\n            No buttons can be attached this way, so rich_direct mode never shows\n            a Stop button. Running commands are updated by editing the same\n            message directly; the final result uses the same path.\n\n            This is gated purely by the Premium check:\n\n            * ``_is_premium()`` returns True  -> try the native rich edit;\n            * returns False (account without Premium, or the check itself\n           `
- L1862: `<tg-button type="disabled"{…}>{…}</tg-button>`
- L1874: `<blockquote>{…}</blockquote>`
- L1875: `<pre><code class="language-bash">$ {…}</code></pre>`
- L1880: `<tg-button-row><tg-button type="url" style="primary" url="{…}">{…}</tg-button></tg-button-row>`
- L1904: ` · <a href="{…}">{…}</a>`
- L1908: `{…} <b>{…}</b> · <code>{…}</code> · exit {…} · {…}{…}`
- L1966: `{…} <i>{…}</i>`
- L1985: `{…} <i>{…} ({…})</i>`
- L2001: `{…} <i>{…}</i>`
- L2011: `{…} <i>{…}</i>`
- L2047: `{…} <i>{…}</i>`
- L2053: `{…} <i>{…}</i> <pre>{…}</pre>`
- L2089: `{…} <i>{…}</i>`
- L2111: `{…} <i>{…}</i>`
- L2168: `⚠️ <code>{…}</code>`
- L2180: `⚠️ <code>{…}</code>`
- L2201: `{…} <i>{…}</i>`
- L2219: `{…} <i>{…}</i>`
- L2251: `{…} <i>{…}</i>`
- L2260: ` <code>@{…}</code>`
- L2264: `{…} <i>stdin{…} ← </i><code>{…}</code>`
- L2270: `{…} <i>{…}{…}</i>`
- L2275: `{…} <i>{…}{…}</i>`
- L2280: `{…} <i>stdin{…} closed (stdin_eof enabled?)</i>`
- L2286: `{…} <i>stdin error{…}:</i> <code>{…}</code>`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×30, `<blockquote`×5, `<tg-emoji`×32, `style\s*=\s*"primary"`×1, `style\s*=\s*"link"`×1, `rich`×122, `Button\.switch_inline`×2

## `evaluator.py` (857 строк)

### Мета

- L82 `class EvalModule`: `name` = `evaluator`; `version` = `1.1.0`; `author` = `@hairpin00`; `description` = `{'ru': 'Выпoлнeниe Python, JS, Ruby, Go, Rust кoдa', 'uk': 'Виконання коду Python, JS, Ruby, Go, Rust', 'en': 'Execute Python, JS, Ruby, Go, Rust code'}`; `strings` = `{'name': 'eval'}`

### Эмодзи-словарь `CUSTOM_EMOJI` (L31, 4 шт.)

`🧿`→`<tg-emoji emoji-id="5426900601101374618">🧿</tg-emoji>`, `❌`→`<tg-emoji emoji-id="5388785832956016892">❌</tg-emoji>`, `🧬`→`<tg-emoji emoji-id="5368513458469878442">🧬</tg-emoji>`, `💠`→`<tg-emoji emoji-id="5404366668635865453">💠</tg-emoji>`

### Эмодзи-словарь `LANG_EMOJI` (L38, 5 шт.)

`py`→`<tg-emoji emoji-id="5300928913956938544">💻</tg-emoji>`, `js`→`<tg-emoji emoji-id="5301114585393144059">💻</tg-emoji>`, `rb`→`<tg-emoji emoji-id="5303402295428390127">💻</tg-emoji>`, `go`→`<tg-emoji emoji-id="5300888829027165969">💻</tg-emoji>`, `rs`→`<tg-emoji emoji-id="5301209568594894358">💻</tg-emoji>`

### Команды (5)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 159 | `@command` | `py` | `cmd_py` | <code> execute Python code | <кoд> выпoлнить Python кoд | doc_uk=<код> виконати Python код |
| 775 | `@command` | `js` | `cmd_js` | <code> execute JavaScript (Node.js) code | <кoд> выпoлнить JavaScript (Node.js) кoд | doc_uk=<код> виконати JavaScript (Node.js) код |
| 796 | `@command` | `rb` | `cmd_rb` | <code> execute Ruby code | <кoд> выпoлнить Ruby кoд | doc_uk=<код> виконати Ruby код |
| 817 | `@command` | `go` | `cmd_go` | <code> execute Go code | <кoд> выпoлнить Go кoд | doc_uk=<код> виконати Go код |
| 838 | `@command` | `rs` | `cmd_rs` | <code> execute Rust code | <кoд> выпoлнить Rust кoд | doc_uk=<код> виконати Rust код |

### Кнопки `Button.*` (0 вызовов; style: {})

Вызовов `Button.*` нет (кнопки, если есть, собираются словарями/кортежами — см. хардкод ниже).

### ConfigValue — видимы в cfg-меню (6)

- L95: `ConfigValue( "rich_mode", False, description="Show results as a Rich HTML card", validator=Boolean(), )`
- L101: `ConfigValue( "rich_direct", False, description="Premium: turn your own command message into the card (no inline bot)", validator=Boolean(), )`
- L107: `ConfigValue( "rich_big_output", False, description="Rich: up to 12000 chars of output in the card (off: 3500)", validator=Boolean(), )`
- L113: `ConfigValue( "error_pills", False, description="Rich: red label on the error block", validator=Boolean(), )`
- L119: `ConfigValue( "copy_buttons", False, description="Rich: copy buttons under the card", validator=Boolean(), )`
- L125: `ConfigValue( "output_file", False, description="Send the whole output as a file when the card had to cut it", validator=Boolean(), )`

### Ключи текстов `strings/lang/t/s[...]` (19 уникальных, значения — во внешних Strings, в этом файле их нет)

`code`×4(L282), `executed_in`×4(L285), `lang_go`×1(L832), `lang_js`×1(L790), `lang_rb`×1(L811), `lang_rs`×1(L853), `ms`×4(L285), `not_installed`×1(L679), `py`×2(L282), `result_file`×2(L284), `result_header_empty`×1(L713), `result_header_error`×2(L243), `result_header_output`×1(L710), `result_header_return`×1(L254), `result_header_stdout`×1(L249), `usage_go`×1(L829), `usage_js`×1(L787), `usage_rb`×1(L808), `usage_rs`×1(L850)

### Хардкод HTML-текстов в файле (47 строк с разметкой; f-строки показаны с `{…}`)

- L25: `<tg-emoji\b[^>]*>(.*?)</tg-emoji>`
- L32: `<tg-emoji emoji-id="5426900601101374618">🧿</tg-emoji>`
- L33: `<tg-emoji emoji-id="5388785832956016892">❌</tg-emoji>`
- L34: `<tg-emoji emoji-id="5368513458469878442">🧬</tg-emoji>`
- L35: `<tg-emoji emoji-id="5404366668635865453">💠</tg-emoji>`
- L39: `<tg-emoji emoji-id="5300928913956938544">💻</tg-emoji>`
- L40: `<tg-emoji emoji-id="5301114585393144059">💻</tg-emoji>`
- L41: `<tg-emoji emoji-id="5303402295428390127">💻</tg-emoji>`
- L42: `<tg-emoji emoji-id="5300888829027165969">💻</tg-emoji>`
- L43: `<tg-emoji emoji-id="5301209568594894358">💻</tg-emoji>`
- L162: `<code> execute Python code`
- L241: `{…} <code>{…}</code>`
- L249: `{…} <b>{…}</b>\n<blockquote expandable><code>{…}</code></blockquote>`
- L254: `{…} <b>{…}</b>\n<blockquote expandable><code>{…}</code></blockquote>`
- L282: `{…} <b>{…}</b>\n<blockquote expandable><code>{…}</code></blockquote>\n{…} <b>{…}</b>\n<blockquote>{…} <i>{…}</i> <code>{…}{…}</code></blockquote>`
- L284: `</b>\n<blockquote>`
- L285: `</i> <code>`
- L314: `{…} <b>{…}</b>\n<blockquote expandable>{…}</blockquote>`
- L321: `{…} <b>{…}</b>\n<blockquote expandable><code>{…}</code></blockquote>\n{…}\n<blockquote>{…} <i>{…}</i> <code>{…}{…}</code></blockquote>`
- L323: `\n<blockquote>`
- L324: `</i> <code>`
- L355: `<tg-button type="disabled"{…}>{…}</tg-button>`
- L381: `<code class="language-{…}">{…}</code>`
- L382: `<pre>{…}</pre>`
- L388: `<b>{…}</b>`
- L392: `<p>{…}</p>\n<details{…}><summary>{…}</summary>{…}</details>`
- L397: `<details><summary><b>{…}</b> ({…})</summary>{…}</details>`
- L402: `<b>{…}</b>`
- L410: `<code>{…}</code>`
- L415: `<blockquote>{…} {…} {…}</blockquote>`
- L426: `<tg-button type="copy_text" style="link" text="{…}">{…}</tg-button>`
- L537: `Deliver the card. ``make(badges)`` renders the HTML.\n\n        Premium: first try turning the command message itself into the card\n        (no "via bot"), badges then plain <code> badges if refused. Otherwise,\n        or if Telegram refuses, the inline bot sends it. Without Premium the\n        emoji are links; if even that is refused, ordinary characters.\n        `
- L702: `{…} <code>{…}</code>`
- L706: `<code>{…}</code>`
- L728: `{…} <b>{…}</b>\n<blockquote expandable><code>{…}</code></blockquote>\n{…} <b>{…}</b>\n<blockquote>{…} <i>{…}</i> <code>{…}{…}</code></blockquote>`
- L730: `</b>\n<blockquote>`
- L731: `</i> <code>`
- L751: `<blockquote expandable>{…}</blockquote>`
- L753: `<blockquote expandable><code>{…}</code></blockquote>`
- L754: `{…} <b>{…}</b>\n<blockquote expandable><code>{…}</code></blockquote>\n{…} <b>{…}</b>\n{…}\n<blockquote>{…} <i>{…}</i> <code>{…}{…}</code></blockquote>`
- L756: ` <b>`
- L757: `\n<blockquote>`
- L758: `</i> <code>`
- L777: `<code> execute JavaScript (Node.js) code`
- L798: `<code> execute Ruby code`
- L819: `<code> execute Go code`
- L840: `<code> execute Rust code`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×6, `<blockquote`×14, `expandable`×9, `<tg-emoji`×10, `style\s*=\s*"link"`×1, `rich`×25

## `security_module.py` (1886 строк)

### Мета

- L38 `class SecurityRemoval`: `author` = `None`
- L186 `class SecurityModule`: `name` = `security_module`; `version` = `1.0.0`; `author` = `@hairpin00`; `description` = `{'en': 'Unified access control, sudo, admin and security groups', 'ru': 'Единая система прав доступа: sudo, admin и группы безопасности', 'uk': 'Єдина система прав доступу: sudo, admin та групи безпеки'}`; `strings` = `{'name': 'security_chats'}`

### Команды (11)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 917 | `@command` | `sec` | `cmd_sec` | .sec <reply\|@username\|ID> — manage user access | .sec <reply\|@username\|ID> — права доступа пользователя | doc_uk=.sec <reply\|@username\|ID> — керування правами користувача |
| 1094 | `@command` | `id` | `cmd_id` | .id <reply\|username\|id> | .id <reply\|username\|id> | — |
| 1241 | `@command` | `rules` | `cmd_rules` | .rules [reply\|@username\|ID] | .rules [reply\|@username\|ID] | — |
| 1251 | `@command` | `security` | `cmd_security` | .security | .security | — |
| 1514 | `@command` | `addsudo` | `cmd_addsudo` | .addsudo <reply\|@username\|ID> | .addsudo <reply\|@username\|ID> | — |
| 1540 | `@command` | `unsudo` | `cmd_unsudo` | .unsudo <reply\|@username\|ID> | .unsudo <reply\|@username\|ID> | — |
| 1566 | `@command` | `addadmin` | `cmd_addadmin` | .addadmin <reply\|@username\|ID> | .addadmin <reply\|@username\|ID> | — |
| 1592 | `@command` | `unadmin` | `cmd_unadmin` | .unadmin <reply\|@username\|ID> | .unadmin <reply\|@username\|ID> | — |
| 1670 | `@command` | `tsec` | `cmd_tsec` | .tsec [all\|@username\|ID\|reply] <rule> [--chat\|--pm] [--block] [--temp hN mN sN] | .tsec [all\|@username\|ID\|reply] <rule> [--chat\|--pm] [--block] [--temp hN mN sN] | — |
| 1722 | `@command` | `utsec` | `cmd_utsec` | .utsec [all\|@username\|ID\|reply] <rule> [--chat\|--pm] [--block] [--temp hN mN sN] | .utsec [all\|@username\|ID\|reply] <rule> [--chat\|--pm] [--block] [--temp hN mN sN] | — |
| 1775 | `@command` | `sgroup` | `cmd_sgroup` | .sgroup [create <group>\|delete <group>\|add <group> <user>\|remove <group> <user>\|grant\|deny <group> <rule>] | .sgroup [create <group>\|delete <group>\|add <group> <user>\|remove <group> <user>\|grant\|deny <group> <rule>] | — |

### Кнопки `Button.*` (35 вызовов; style: {None: 23, 'danger': 2, 'primary': 9, 'success': 1})

- L336 `Button.self.Button.inline`: `self.Button.inline(self.strings["view_prev"], self._security_page, args=(page, index - 1))`
- L338 `Button.self.Button.inline`: `self.Button.inline(self.strings["view_next"], self._security_page, args=(page, index + 1))`
- L341 `Button.self.Button.inline`: `self.Button.inline(f'{self.strings[f"view_{tab}"]} · {count}', self._security_page, args=(tab,), style="primary" if tab == page else None)`
- L346 `Button.self.Button.inline`: `self.Button.inline(f'{self.strings["view_tsec_grants"]} · {len(tsec_grants)}', self._security_page, args=("tsec",), style="primary" if page == "tsec" else None)`
- L348 `Button.self.Button.inline`: `self.Button.inline(f'{self.strings["view_tsec_blocks"]} · {len(tsec_blocks)}', self._security_page, args=("tsec_blocks",), style="primary" if page == "tsec_blocks" else None)`
- L351 `Button.self.Button.inline`: `self.Button.inline(self.strings["view_tsec_help"], self._security_page, args=("tsec_help",), style="primary" if page == "tsec_help" else None)`
- L354 `Button.self.Button.inline`: `self.Button.inline(self.strings["view_refresh"], self._security_page, args=(page, index))`
- L358 `self.Button.rich.inline` style=`danger`: `self.Button.rich.inline(self.strings["view_delete"], self._security_delete, args=(page, index, group, owner, field, value), style="danger", html_tag=True)`
- L455 `self.Button.rich.inline`: `self.Button.rich.inline(self.strings[label], self._security_finish_removal, args=(removal, undo), style=style, html_tag=True)`
- L698 `Button.self.Button.inline`: `self.Button.inline( f"{'✅' if allowed else '🚫'} {localized['label']}", self._sec_toggle_category, args=(user_id, key), ttl=self._SEC_MENU_TTL, style="success" if allowed else "danger", )`
- L709 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings["btn_cmds"], self._sec_commands, args=(user_id,), ttl=self._SEC_MENU_TTL, style="primary", )`
- L716 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings["btn_inline_cmds"], self._sec_inline_commands, args=(user_id,), ttl=self._SEC_MENU_TTL, style="primary", )`
- L725 `Button.self.Button.inline` style=`success`: `self.Button.inline( self.strings["btn_allow_all"], self._sec_allow_all, args=(user_id,), ttl=self._SEC_MENU_TTL, style="success", )`
- L732 `Button.self.Button.inline` style=`danger`: `self.Button.inline( self.strings["btn_deny_all"], self._sec_deny_all, args=(user_id,), ttl=self._SEC_MENU_TTL, style="danger", )`
- L741 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings["btn_close"], self._sec_close, ttl=self._SEC_MENU_TTL, style="primary", )`
- L804 `Button.self.Button.inline`: `self.Button.inline( f"{'✅' if allowed else '🚫'} {cmd}", self._sec_toggle_command, args=(user_id, cmd, page), ttl=self._SEC_MENU_TTL, style="success" if allowed else "danger", )`
- L814 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "<", self._sec_command_page, args=(user_id, page - 1), ttl=self._SEC_MENU_TTL, style="primary", )`
- L819 `Button.self.Button.inline` style=`primary`: `self.Button.inline( ">", self._sec_command_page, args=(user_id, page + 1), ttl=self._SEC_MENU_TTL, style="primary", )`
- L826 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings["percmd_back"], self._sec_back, args=(user_id,), ttl=self._SEC_MENU_TTL, style="primary", )`
- L870 `Button.self.Button.inline`: `self.Button.inline( f"{'✅' if states[cmd] else '🚫'} {cmd}", self._sec_toggle_inline, args=(user_id, cmd, states[cmd], page), ttl=self._SEC_MENU_TTL, style="success" if states[cmd] else "danger", )`
- L880 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "<", self._sec_inline_page, args=(user_id, page - 1), ttl=self._SEC_MENU_TTL, style="primary", )`
- L885 `Button.self.Button.inline` style=`primary`: `self.Button.inline( ">", self._sec_inline_page, args=(user_id, page + 1), ttl=self._SEC_MENU_TTL, style="primary", )`
- L892 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings["percmd_back"], self._sec_back, args=(user_id,), ttl=self._SEC_MENU_TTL, style="primary", )`
- L1401 `Button.self.Button.inline`: `self.Button.inline(name, self._on_add_role_group, args=(user_id, role, name))`
- L1404 `Button.self.Button.inline`: `self.Button.inline(self.strings["role_group_skip"], self._on_skip_role_group, args=(user_id, role))`
- L1534 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_confirm"], self._on_confirm_sudo, args=(user_id,))`
- L1535 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_cancel"], self._on_cancel)`
- L1560 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_confirm"], self._on_confirm_unsudo, args=(user_id,))`
- L1561 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_cancel"], self._on_cancel)`
- L1586 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_confirm"], self._on_confirm_sadmin, args=(user_id,))`
- L1587 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_cancel"], self._on_cancel)`
- L1612 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_confirm"], self._on_confirm_unsadmin, args=(user_id,))`
- L1613 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_cancel"], self._on_cancel)`
- L1821 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_confirm_delete"], self._on_confirm_delete_group, args=(name,))`
- L1822 `Button.self.Button.inline`: `self.Button.inline(self.strings["btn_cancel"], self._on_cancel)`

### Ключи текстов `strings/lang/t/s[...]` (67 уникальных, значения — во внешних Strings, в этом файле их нет)

`access_allowed`×1(L661), `access_allowed_group`×1(L665), `access_denied`×1(L663), `action_cancelled`×1(L1512), `admin_removed`×1(L1491), `btn_allow_all`×1(L726), `btn_cancel`×5(L1535), `btn_close`×1(L742), `btn_cmds`×1(L710), `btn_confirm`×4(L1534), `btn_confirm_delete`×1(L1821), `btn_deny_all`×1(L733), `btn_inline_cmds`×1(L717), `confirm_sadmin_title`×1(L1583), `confirm_sudo_title`×1(L1531), `confirm_unsadmin_title`×1(L1609), `confirm_unsudo_title`×1(L1557), `inlinecmd_empty`×1(L854), `inlinecmd_title`×1(L852), `not_owner`×9(L925), `percmd_back`×2(L827), `percmd_title`×1(L786), `role_group_added`×1(L1424), `role_group_missing`×1(L1415), `role_group_prompt`×1(L1405), `role_group_skip`×1(L1404), `sec_access_footer`×1(L673), `sec_access_title`×1(L647), `sec_access_usage`×1(L930), `sec_user_already`×2(L1528), `sec_user_not_in_list`×2(L1554), `sgroup_already_exists`×1(L1807), `sgroup_args_hint`×2(L1798), `sgroup_confirm_delete`×1(L1818), `sgroup_created`×1(L1811), `sgroup_deleted`×1(L1502), `sgroup_list_empty`×1(L1788), `sgroup_list_title`×1(L1792), `sgroup_not_found`×5(L1504), `sgroup_usage`×2(L1886), `sgroup_user_added`×1(L1847), `sgroup_user_in_group`×1(L1842), `sgroup_user_not_in_group`×1(L1864), `sgroup_user_removed`×1(L1869), `sudo_removed`×1(L1462), `tsec_help`×1(L411), `tsec_usage`×3(L1688), `usage_sadmin`×1(L1575), `usage_sudo`×1(L1523), `usage_unsadmin`×1(L1601), `usage_unsudo`×1(L1549), `user_not_found`×5(L1247), `utsec_not_found`×1(L1764), `utsec_removed`×1(L1773), `utsec_usage`×2(L1736), `view_delete`×1(L358), `view_group`×1(L439), `view_next`×1(L338), `view_page_number`×1(L408), `view_prev`×1(L336), `view_refresh`×1(L354), `view_removed`×1(L454), `view_tag_block`×1(L309), `view_tsec_blocks`×1(L348), `view_tsec_grants`×1(L346), `view_tsec_help`×1(L351), `view_undo_unavailable`×1(L1325)

### Хардкод HTML-текстов в файле (23 строк с разметкой; f-строки показаны с `{…}`)

- L286: `<ul>`
- L287: `<details><summary>{…}</summary>{…}</details>`
- L311: `<code>{…}</code>`
- L312: `<tg-button type="disabled">{…}</tg-button>`
- L391: `<a href="tg://user?id={…}">{…}</a>`
- L409: `<aside><b>{…}</b></aside>`
- L423: `<code>{…}</code> {…} {…}`
- L429: `<blockquote>{…}</blockquote>`
- L439: `<aside><b>{…}:</b> <code>{…}</code></aside>`
- L458: `<blockquote><b>{…}</b><p>{…}</p></blockquote>`
- L668: `<tg-emoji emoji-id="5260416304224936047">✅</tg-emoji>`
- L672: `<blockquote expandable>`
- L786: `<blockquote>`
- L793: `{…} <code>{…}</code> - <em>{…}</em>`
- L852: `<blockquote>`
- L860: `{…} <code>{…}</code> - <em>{…}</em>`
- L1138: `<code>{…}</code>`
- L1238: `<code>none</code>`
- L1239: `<code>uid={…}, granted rules</code>\n<blockquote>{…}</blockquote>`
- L1711: `<code>{…}</code>: <code>{…}</code> ({…})`
- L1775: `.sgroup [create <group>\|delete <group>\|add <group> <user>\|remove <group> <user>\|grant\|deny <group> <rule>]`
- L1797: `• <b>{…}</b>: {…} users, {…} rules`
- L1884: `<code>{…}</code>: <code>{…}</code> ({…})`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×15, `<blockquote`×6, `expandable`×1, `<tg-emoji`×2, `style\s*=\s*"primary"`×13, `style\s*=\s*"danger"`×2, `style\s*=\s*"success"`×4, `rich`×4, `Button\.inline`×33

## `command.py` (384 строк)

### Мета

- L15 `class CommandModule`: `name` = `command`; `version` = `1.2.0`; `author` = `@hairpin00`; `description` = `{'ru': 'Oбpaбoтчики кoмaнд бoтa', 'en': 'Bot command handlers', 'uk': 'Обробники команд бота'}`; `strings` = `{'name': 'command'}`

### Команды (5)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 47 | `@bot_command` | `start` | `cmd_start` | — | — | — |
| 74 | `@bot_command` | `profile` | `cmd_profile` | — | — | — |
| 113 | `@bot_command` | `init` | `cmd_init` | — | — | — |
| 154 | `@bot_command` | `delete_mcub_bot` | `cmd_delete_bot` | — | — | — |
| 165 | `@bot_command` | `ping` | `cmd_ping` | — | — | — |

### Кнопки `Button.*` (15 вызовов; style: {None: 5, 'primary': 8, 'success': 1, 'danger': 1})

- L62 `Button.self.Button.url`: `self.Button.url( s["github_repo"], "https://github.com/hairpin01/MCUB-fork" )`
- L65 `Button.self.Button.url`: `self.Button.url( s["original_mcub"], "https://github.com/Mitrichdfklwhcluio/MCUBFB", )`
- L70 `Button.self.Button.url`: `self.Button.url(s["support"], "https://t.me/+LVnbdp4DNVE5YTFi")`
- L90 `Button.self.Button.url`: `self.Button.url( s["github_repo"], "https://github.com/hairpin01/MCUB-fork" )`
- L133 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "RU", self.cb_language, data="start_lang_ru", style="primary", )`
- L139 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "EN", self.cb_language, data="start_lang_en", style="primary", )`
- L206 `Button.self.Button.url`: `self.Button.url( self.strings("github_repo"), "https://github.com/hairpin01/MCUB-fork", )`
- L216 `Button.self.Button.inline` style=`success`: `self.Button.inline( "Yes / Дa", self.cb_backup, data="backup_setup_yes", style="success" )`
- L219 `Button.self.Button.inline` style=`danger`: `self.Button.inline( "No / Heт", self.cb_backup, data="backup_setup_no", style="danger" )`
- L242 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "2h", self.cb_backup, data="backup_interval:2", style="primary", )`
- L248 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "4h", self.cb_backup, data="backup_interval:4", style="primary", )`
- L254 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "6h", self.cb_backup, data="backup_interval:6", style="primary", )`
- L262 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "12h", self.cb_backup, data="backup_interval:12", style="primary", )`
- L268 `Button.self.Button.inline` style=`primary`: `self.Button.inline( "24h", self.cb_backup, data="backup_interval:24", style="primary", )`
- L276 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings("backup_skip"), self.cb_backup, data="backup_skip", style="primary", )`

### Ключи текстов `strings/lang/t/s[...]` (34 уникальных, значения — во внешних Strings, в этом файле их нет)

`backup_created`×2(L368), `backup_disabled`×4(L382), `backup_enable`×1(L226), `backup_enabled`×2(L373), `backup_interval`×1(L285), `backup_not_found`×2(L377), `backup_setup`×9(L226), `backup_skip`×1(L277), `choose_language`×1(L130), `developers`×1(L55), `fork`×1(L56), `github_repo`×3(L91), `goodbye`×1(L162), `hello`×1(L54), `hello_installed`×1(L190), `info`×1(L194), `kernel_version`×1(L86), `list_modules`×1(L199), `load`×1(L197), `logs`×1(L193), `main_commands`×1(L191), `module_management`×1(L196), `module_name`×1(L198), `name`×1(L84), `new_prefix`×1(L192), `original`×1(L57), `original_mcub`×1(L66), `ping`×1(L195), `prefix`×1(L85), `profile`×1(L83), `remove`×1(L198), `setprefix`×1(L192), `start_init_error`×1(L45), `support`×1(L70)

### Хардкод HTML-текстов в файле (26 строк с разметкой; f-строки показаны с `{…}`)

- L54: `<b>{…}</b>\n{…}\n<blockquote>{…} @Hairpin00\n{…} @Mitrichq</blockquote>`
- L55: `\n<blockquote>`
- L83: `<b>{…}</b>\n<b>{…}</b> {…} {…}\n<b>{…}</b> <code>{…}</code>\n<b>{…}</b> {…}`
- L84: `\n<b>`
- L85: `</b> <code>`
- L162: `<b>{…}</b>`
- L168: `<blockquote><tg-emoji emoji-id="6010179991944305029">☺️</tg-emoji> Pong!</blockquote>`
- L190: `<b>{…}</b>\n\n<b>{…}</b>\n<blockquote>{…} <code>.setprefix {…}</code>\n{…} <code>.logs</code>\n{…} <code>.info</code>\n{…} <code>.ping</code></blockquote>\n\n<b>{…}</b>\n<blockquote>{…} <code>.iload</code>\n{…} <code>.um [{…}]</code>\n{…} <code>.dlm</code></blockquote>\n\n`
- L191: `</b>\n<blockquote>`
- L192: ` <code>.setprefix `
- L193: ` <code>.logs</code>\n`
- L194: ` <code>.info</code>\n`
- L195: ` <code>.ping</code></blockquote>\n\n<b>`
- L196: `</b>\n<blockquote>`
- L197: ` <code>.iload</code>\n`
- L198: ` <code>.um [`
- L199: ` <code>.dlm</code></blockquote>\n\n`
- L226: `<b>{…}</b>\n\n{…}`
- L285: `<b>{…}</b>\n\n{…}`
- L291: `<b>{…}</b>\n\n{…}`
- L320: `<b>{…}</b>\n\n{…}\n\nInterval: {…}h`
- L325: `<b>{…}</b>\n\n{…} ({…}h)`
- L333: `<b>{…}</b>\n\n{…}`
- L368: `<b>{…}</b>\n\n{…}\n\nInterval: {…}h`
- L373: `<b>{…}</b>\n\n{…} ({…}h)`
- L382: `<b>{…}</b>\n\n{…}`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×17, `<blockquote`×4, `<tg-emoji`×1, `style\s*=\s*"primary"`×8, `style\s*=\s*"danger"`×1, `style\s*=\s*"success"`×1, `rich`×4, `Button\.url`×5, `Button\.inline`×10, `event\.answer\(`×1, `alert\s*=\s*True`×1

## `log_bot.py` (908 строк)

### Мета

- L41 `class LogBot`: `name` = `log_bot`; `description` = `{'ru': 'Moдyль лoгиpoвaния', 'uk': 'Модуль логування', 'en': 'Log bot module'}`; `author` = `@Hairpin00`; `version` = `1.1.0`; `strings` = `{'name': 'log_bot'}`

### Команды (1)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 704 | `@command` | `log_setup` | `log_setup_handler` | setup logging chat | нacтpoить чaт для лoгoв | doc_uk=налаштувати чат для логів |

### Кнопки `Button.*` (3 вызовов; style: {'primary': 2, 'danger': 1})

- L219 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.lang["new_commits_btn"], self.on_update_callback, style="primary" )`
- L356 `Button.self.Button.inline` style=`danger`: `self.Button.inline( self.strings("sig_btn_force"), self.on_force_update_callback, args=(result.sha,), style="danger", )`
- L362 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings("sig_btn_skip"), self.on_skip_update_callback, args=(result.sha,), style="primary", )`

### ConfigValue — видимы в cfg-меню (5)

- L54: `ConfigValue( "banner_url", default="https://raw.githubusercontent.com/hairpin01/MCUB-fork/refs/heads/main/img/start_userbot.png", description="banner url for start_userbot message", validator=String(), )`
- L60: `ConfigValue( "start_message", default="", description=( "Custom text for startup log message. Available placeholders:\n" "{mcub}, {kernel_version}, {started}, {commit_sha},\n" "{commit_url}, {update_status}, {update_status_link},\n" "{branch}, {module_version}, {module_name},\n" "{module_version_text}, {prefix}, {error_load_modules}" ), validator=P…`
- L72: `ConfigValue( "placeholders", default="", description="Available placeholders (auto-generated, read-only)", validator=String(), )`
- L78: `ConfigValue( "auto_update", default=False, description="Auto update MCUB", validator=Boolean(), )`
- L85: `ConfigValue( "chat_id", default=0, description=lambda mod: f"log chat id (saving for kernel config, module key not edit)\nnow the value is: {mod.kernel.config['log_chat_id']}", validator=Integer(), on_change=lambda mod, old, new: mod.apply_chat_id(old, new), )`

### Ключи текстов `strings/lang/t/s[...]` (37 уникальных, значения — во внешних Strings, в этом файле их нет)

`and_more_commits`×1(L215), `avatar_error`×1(L557), `banner_load`×3(L239), `bot_add_error`×1(L648), `bot_added`×1(L640), `bot_prepare_error`×3(L599), `chat_create_error`×1(L587), `chat_id_error`×1(L512), `creating_log_group`×1(L469), `error`×1(L278), `git_error`×2(L143), `git_timeout`×1(L130), `invite_error`×1(L570), `log_setup_fail`×1(L717), `log_setup_success`×1(L714), `log_setup_title`×1(L711), `new_commits_btn`×1(L220), `new_commits_header`×1(L200), `prefix`×1(L762), `searching_logs`×1(L466), `send_log_error`×1(L875), `setup_log_group`×1(L449), `sig_btn_force`×1(L357), `sig_btn_skip`×1(L363), `sig_forcing`×1(L416), `sig_mismatch`×1(L353), `sig_skipped`×1(L435), `started`×2(L753), `startup_error`×1(L829), `startup_via_bot`×1(L808), `startup_via_userbot`×1(L825), `up_to_date`×1(L139), `update_done`×1(L340), `update_error`×2(L401), `update_running`×1(L375), `update_status`×1(L755), `updates_available`×1(L137)

### Хардкод HTML-текстов в файле (10 строк с разметкой; f-строки показаны с `{…}`)

- L208: `<blockquote><code>{…}</code> {…} \| {…} \| By {…}</blockquote>`
- L215: `<blockquote>{…}</blockquote>`
- L725: `<tg-emoji emoji-id="5470015630302287916">🔮</tg-emoji><tg-emoji emoji-id="5469945764069280010">🔮</tg-emoji><tg-emoji emoji-id="5469943045354984820">🔮</tg-emoji><tg-emoji emoji-id="5469879466954098867">🔮</tg-emoji>`
- L747: `<b><a href="{…}">{…}</a></b>`
- L749: `<b>{…}</b>`
- L753: `<b>{…}</b> <b>{…}</b> {…}\n<blockquote><b><tg-emoji emoji-id="5368585403467048206">🔭</tg-emoji> GitHub commit SHA:</b> <code>{…}</code>\n<tg-emoji emoji-id="5467480195143310096">🎩</tg-emoji> <b>{…}:</b> <i>{…}</i>\n<tg-emoji emoji-id="5436275698664759373">🌂</tg-emoji> <b>branch:</b> <code>{…}</code>\n{…}{…}`
- L754: `</code>\n<tg-emoji emoji-id="5467480195143310096">🎩</tg-emoji> <b>`
- L755: `</i>\n<tg-emoji emoji-id="5436275698664759373">🌂</tg-emoji> <b>branch:</b> <code>`
- L760: `\n<tg-emoji emoji-id="5467928559664242360">❗</tg-emoji> <b>Error load modules:</b> <code>{…}</code></blockquote>`
- L762: `\n<tg-emoji emoji-id="5426900601101374618">🧿</tg-emoji> <b><i>{…}:</i></b> <code>{…}</code>`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×10, `<blockquote`×3, `<tg-emoji`×9, `style\s*=\s*"primary"`×2, `style\s*=\s*"danger"`×1, `Button\.inline`×3

## `updates.py` (554 строк)

### Мета

- L72 `class UpdatesMod`: `name` = `updates`; `description` = `{'ru': 'Moдyль oбнoвлeний', 'en': 'Update module', 'uk': 'Модуль оновлень'}`; `version` = `1.1.0`; `author` = `@Hairpin00`; `strings` = `{'name': 'updates'}`

### Эмодзи-словарь `self.PREMIUM_EMOJI` (L111)

`{ "bar": ( self.strings("material_emoji")("process_bar_pr_1") + self.strings("material_emoji")("process_bar_pr_2") + self.strings("material_emoji")("process_bar_pr_3") ), "telescope": self.strings("material_emoji")("load_3"), "alembic": '<tg-emoji emoji-id="5332654441508119011">⚗️</tg-emoji>', "package": '<tg-emoji emoji-id="5399898266265475100">📦</tg-emoji>', }`

### Команды (3)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 363 | `@command` | `restart` | `restart_handler` | restart userbot | пepeзaпycтить юзepбoт | doc_uk=перезапустити юзербот |
| 458 | `@command` | `update` | `cmd_update` | update MCUB-fork from git | oбнoвить MCUB-fork из git | doc_uk=оновити MCUB-fork з git |
| 537 | `@command` | `stop` | `cmd_stop` | stop userbot | ocтaнoвить юзepбoт | doc_uk=зупинити юзербот |

### Кнопки `Button.*` (3 вызовов; style: {'success': 1, 'danger': 1, 'primary': 1})

- L285 `Button.self.Button.inline` style=`success`: `self.Button.inline( self.strings("buttons")("update"), self.cb_update if not telethon else self.cb_update_telethon, data=(mod_name, url), style="success", )`
- L401 `Button.self.Button.inline` style=`danger`: `self.Button.inline( self.strings("sig_btn_force"), self.cb_force_update, args=(result.sha, chat_id, thread_id), style="danger", )`
- L407 `Button.self.Button.inline` style=`primary`: `self.Button.inline( self.strings("sig_btn_skip"), self.cb_skip_update, args=(result.sha,), style="primary", )`

### ConfigValue — видимы в cfg-меню (1)

- L85: `ConfigValue( "auto_update", False, description="auto update module/telethon", validator=Boolean(), )`

### Ключи текстов `strings/lang/t/s[...]` (16 уникальных, значения — во внешних Strings, в этом файле их нет)

`already_updated`×1(L483), `bar`×2(L322), `buttons`×1(L286), `error`×2(L439), `git_pull_success`×1(L508), `material_emoji`×4(L117), `restarting`×1(L377), `sig_btn_force`×1(L402), `sig_btn_skip`×1(L408), `sig_force_done`×1(L446), `sig_forcing`×1(L429), `sig_mismatch`×1(L400), `sig_skipped`×1(L455), `stopping`×1(L546), `telescope`×2(L282), `update_success`×1(L515)

### Хардкод HTML-текстов в файле (7 строк с разметкой; f-строки показаны с `{…}`)

- L118: `<tg-emoji emoji-id="5332654441508119011">⚗️</tg-emoji>`
- L119: `<tg-emoji emoji-id="5399898266265475100">📦</tg-emoji>`
- L274: `<h1>Update available for <code>{…}</code> {…} {…}</h1><hr/>\n<table>\n  <tr>\n    <td align="center" valign="middle"><code>{…}</code> <b>→</b> <mark>{…}</mark></td>\n  </tr></table><hr/>\n<aside>{…}</aside><hr/>\n<aside>{…}</aside><hr/>\n<aside>{…} {…}<cite>URL</cite></aside><hr/>`
- L275: `</h1><hr/>\n<table>\n  <tr>\n    <td align="center" valign="middle"><code>`
- L278: `</code> <b>→</b> <mark>`
- L355: `<tg-emoji emoji-id="5470015630302287916">🔮</tg-emoji><tg-emoji emoji-id="5469945764069280010">🔮</tg-emoji><tg-emoji emoji-id="5469943045354984820">🔮</tg-emoji><tg-emoji emoji-id="5469879466954098867">🔮</tg-emoji>`
- L376: `<blockquote>{…} <i>{…}</i></blockquote>`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×7, `<blockquote`×1, `<tg-emoji`×6, `style\s*=\s*"primary"`×1, `style\s*=\s*"danger"`×1, `style\s*=\s*"success"`×1, `rich`×5, `Button\.inline`×3

## `api_protection.py` (1327 строк)

### Мета

- Класса модуля с `name/version/author/description` нет — регистрация через `register(kernel)` (см. команды ниже).

### Команды (4)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 1097 | `@command` | `api_protection` | `api_protection_handler` | show/configure API protection | пoкaзaть/нacтpoить зaщитy API | doc_uk=показати/налаштувати захист API |
| 1180 | `@command` | `api_reset` | `api_reset_handler` | reset API protection stats | cбpocить cтaтиcтикy зaщиты API | doc_uk=скинути статистику захисту API |
| 1193 | `@command` | `api_suspend` | `api_suspend_handler` | <seconds> - temporarily suspend API protection | <ceкyнды> - пpиocтaнoвить зaщитy API | doc_uk=<секунди> - тимчасово призупинити захист API |
| 1209 | `@command` | `lockdown` | `lockdown_handler` | toggle ultra-strict lockdown (blocks profile edits, chat creation, etc.) | вкл/выкл жёcткyю блoкиpoвкy (peдaктиpoвaниe пpoфиля, coздaниe чaтoв и т.д.) | doc_uk=увімк/вимк жорстке блокування (редагування профілю, створення чатів тощо) |

### Inline/callback-хендлеры (2)

- L1324 `register_callback_handler`: `kernel.register_callback_handler( b"api_protection_", api_protection_callback_handler )`
- L1327 `register_callback_handler`: `kernel.register_callback_handler(b"api_prot_mode_", api_protection_callback_handler)`

### Кнопки `Button.*` (6 вызовов; style: {'success': 1, 'danger': 1, 'primary': 4})

- L1112 `Button.inline` style=`success`: `Button.inline(yes_label, b"api_protection_yes", style="success")`
- L1113 `Button.inline` style=`danger`: `Button.inline(no_label, b"api_protection_no", style="danger")`
- L1252 `Button.inline` style=`primary`: `Button.inline( "🥽 safe", b"api_prot_mode_safe", style="primary", )`
- L1259 `Button.inline` style=`primary`: `Button.inline( "🔬 strict", b"api_prot_mode_strict", style="primary", )`
- L1266 `Button.inline` style=`primary`: `Button.inline( "🤧 off", b"api_prot_mode_off", style="primary", )`
- L1273 `Button.inline` style=`primary`: `Button.inline( default_mode_tpl.format(mode=current_mode), b"api_prot_mode_default", style="primary", )`

### ConfigValue — видимы в cfg-меню (20)

- L429: `ConfigValue( "time_sample", 30, description="Time window for sample (seconds)", validator=Integer(min=1), )`
- L435: `ConfigValue( "limit_profile", "normal", description="API limit profile: conservative (100/30s), normal (200/30s), aggressive (350/30s), custom", validator=Choice( choices=["conservative", "normal", "aggressive", "custom"], ), )`
- L443: `ConfigValue( "limit_action", "wait", description="Action on API limit: wait, raise, or drop", validator=Choice(choices=["wait", "raise", "drop"]), )`
- L449: `ConfigValue( "custom_threshold", 200, description="Custom threshold (req/30s) - used when profile is 'custom'", validator=Integer(min=1), )`
- L455: `ConfigValue( "local_floodwait", 30, description="Local floodwait duration (seconds)", validator=Integer(min=1), )`
- L461: `ConfigValue( "ignore_methods", ["GetMessagesRequest"], description="Methods to ignore", validator=ListValidator(item_type=str), )`
- L467: `ConfigValue( "enable_protection", True, description="Enable API protection", validator=Boolean(), )`
- L473: `ConfigValue( "join_channel_mode", "allow", description="JoinChannelRequest behavior: allow, raise, or drop", validator=Choice(choices=["allow", "raise", "drop"]), )`
- L479: `ConfigValue( "mcub_mode", "safe", description="MCUB protection mode", validator=Choice(choices=["off", "safe", "strict", "custom"]), )`
- L485: `ConfigValue( "mcub_dry_run", False, description="Observe violations without blocking", validator=Boolean(), )`
- L491: `ConfigValue( "mcub_allowlist", [], description="Methods excluded in custom mode", validator=ListValidator(item_type=str), )`
- L497: `ConfigValue( "mcub_lockdown", False, description="Lockdown mode - blocks profile edits, chat creation, etc.", validator=Boolean(), )`
- L503: `ConfigValue( "enable_analytics", True, description="Enable analytics", validator=Boolean(), )`
- L509: `ConfigValue( "zscore_threshold", 3.0, description="Z-score anomaly threshold", validator=Float(min=0.0), )`
- L515: `ConfigValue( "warn_percent", 90, description="Warning threshold percentage", validator=Integer(min=0, max=100), )`
- L521: `ConfigValue( "predict_window", 10, description="Prediction window", validator=Integer(min=1), )`
- L527: `ConfigValue( "baseline_window", 300, description="Baseline window (seconds)", validator=Integer(min=10), )`
- L533: `ConfigValue( "profile_min_samples", 50, description="Minimum samples for profile", validator=Integer(min=1), )`
- L539: `ConfigValue( "predict_alert_cooldown", 10, description="Predict alert cooldown (seconds)", validator=Integer(min=1), )`
- L545: `ConfigValue( "warn_alert_cooldown", 30, description="Warn alert cooldown (seconds)", validator=Integer(min=1), )`

### Ключи текстов `strings/lang/t/s[...]` (17 уникальных, значения — во внешних Strings, в этом файле их нет)

`analyze_eta_in`×1(L382), `analyze_eta_now`×1(L380), `analyze_eta_safe`×1(L378), `analyze_profile_insufficient`×1(L388), `api_analyze_report`×1(L408), `api_overload_notify`×1(L1049), `api_param_error`×2(L1172), `api_param_set`×1(L1164), `api_predict_block`×1(L968), `api_protection_disabled`×1(L1131), `api_protection_enabled`×1(L1128), `api_protection_usage`×2(L1203), `api_reset_done`×1(L1191), `api_suspend`×1(L1207), `api_warn_threshold`×1(L953), `are_you_sure`×1(L1118), `mcub_violation`×1(L838)

### Хардкод HTML-текстов в файле (5 строк с разметкой; f-строки показаны с `{…}`)

- L1195: `<seconds> - temporarily suspend API protection`
- L1230: `<tg-emoji emoji-id="5368585403467048206">🪬</tg-emoji>`
- L1285: `<tg-emoji emoji-id="5368585403467048206">🪬</tg-emoji> {…}`
- L1293: `<tg-emoji emoji-id="5368585403467048206">🪬</tg-emoji> {…}`
- L1318: `<tg-emoji emoji-id="5368585403467048206">🪬</tg-emoji> {…} . {…}`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×17, `<tg-emoji`×4, `style\s*=\s*"primary"`×4, `style\s*=\s*"danger"`×1, `style\s*=\s*"success"`×1, `Button\.inline`×6

## `userbot-backup.py` (1290 строк)

### Мета

- L133 `class Backup`: `name` = `userbot-backup`; `version` = `2.0.0`; `author` = `@Hairpin00`; `description` = `{'ru': 'Pacшиpeннoe peзepвнoe кoпиpoвaниe', 'uk': 'Розширене резервне копіювання', 'en': 'Advanced backup'}`; `strings` = `{'name': 'userbot_backup'}`

### Эмодзи-словарь `_E` (L115, 12 шт.)

`hourglass`→`<tg-emoji emoji-id="5426958067763804056">⏳</tg-emoji>`, `check`→`<tg-emoji emoji-id="5118861066981344121">✅</tg-emoji>`, `cross`→`<tg-emoji emoji-id="5388785832956016892">❌</tg-emoji>`, `warning`→`<tg-emoji emoji-id="5409235172979672859">⚠️</tg-emoji>`, `settings`→`<tg-emoji emoji-id="5332654441508119011">⚙️</tg-emoji>`, `clock`→`<tg-emoji emoji-id="5326015457155620929">🧳</tg-emoji>`, `box`→`<tg-emoji emoji-id="5399898266265475100">📦</tg-emoji>`, `refresh`→`<tg-emoji emoji-id="5332600281970517875">🔄</tg-emoji>`, `lock`→`<tg-emoji emoji-id="5447644880824181073">🔐</tg-emoji>`, `cloud`→`<tg-emoji emoji-id="5359954476607521990">☁️</tg-emoji>`, `trash`→`<tg-emoji emoji-id="5380186498827373381">🗑️</tg-emoji>`, `list`→`<tg-emoji emoji-id="5411192149058289173">☁️</tg-emoji>`

### Команды (3)

| L | Декоратор | Команда | Функция | doc_en | doc_ru | Прочее (aliases/doc_uk/…) |
|---|---|---|---|---|---|---|
| 1057 | `@command` | `backup` | `cmd_backup` | create backup  [config\|db\|modules] [in <time>] [cleanup] [cloud] | coздaть бэкaп  [config\|db\|modules] [in <time>] [cleanup] [cloud] | doc_uk=створити бекап [config\|db\|modules] [in <time>] [cleanup] [cloud] |
| 1150 | `@command` | `restore` | `cmd_restore` | <reply> or list - restore from backup file or show list | <oтвeт> или list - вoccтaнoвить из бэкaпa или пoкaзaть cпиcoк | doc_uk=<відповідь> або list - відновити з бекапу або показати список |
| 1203 | `@command` | `restore_with` | `cmd_restore_with` | <reply> restore encrypted backup with password | <oтвeт> вoccтaнoвить зaшифpoвaнный бэкaп c пapoлeм | doc_uk=<відповідь> відновити зашифрований бекап з паролем |

### Кнопки `Button.*` (2 вызовов; style: {None: 2})

- L700 `Button.self.Button.inline`: `self.Button.inline( self.strings["btn_restore"], self.restore_callback, data=timestamp, )`
- L1179 `Button.self.Button.inline`: `self.Button.inline( label, self.restore_pick_callback, data=str(msg.id) )`

### ConfigValue — видимы в cfg-меню (14)

- L144: `ConfigValue( "backup_chat_id", None, description="Chat ID for storing backups", validator=Integer(), )`
- L150: `ConfigValue( "backup_interval_hours", 12, description="Auto-backup interval in hours (1-168)", validator=Integer(min=1, max=168), )`
- L156: `ConfigValue( "last_backup_time", None, description="Last backup timestamp", validator=String(), )`
- L162: `ConfigValue( "backup_count", 0, description="Total number of backups created", validator=Integer(min=0), )`
- L168: `ConfigValue( "enable_auto_backup", True, description="Enable automatic backups", validator=Boolean(), )`
- L174: `ConfigValue( "exclude_patterns", "", description="Comma-separated glob patterns to exclude (e.g. *.log,*.tmp)", validator=String(), )`
- L180: `ConfigValue( "max_backups", 0, description="Max backup files to keep in chat (0 = unlimited)", validator=Integer(min=0), )`
- L186: `ConfigValue( "encryption_password", "", description="Password for AES archive encryption (empty = disabled)", validator=Secret(), )`
- L192: `ConfigValue( "cloud_provider", "none", description="Cloud storage provider", validator=Choice(choices=["none", "yadisk", "gdrive"]), )`
- L198: `ConfigValue( "cloud_token", "", description="Cloud OAuth token (Yandex Disk or Google Drive)", validator=Secret(), )`
- L204: `ConfigValue( "cloud_also_telegram", True, description="Also send to Telegram when cloud is enabled", validator=Boolean(), )`
- L210: `ConfigValue( "compression_level", 6, description="ZIP compression level (0 = store, 9 = maximum)", validator=Integer(min=0, max=9), )`
- L216: `ConfigValue( "archive_format", "zip", description="Archive format", validator=Choice(choices=["zip", "tar.gz"]), )`
- L222: `ConfigValue( "auto_restore_config", True, description="Attempt to auto-restore config.json on startup if missing", validator=Boolean(), )`

### Ключи текстов `strings/lang/t/s[...]` (35 уникальных, значения — во внешних Strings, в этом файле их нет)

`backup_created`×1(L1146), `backup_failed`×1(L1148), `box`×2(L1017), `btn_restore`×1(L701), `check`×1(L1025), `cleanup_done`×1(L1079), `clock`×1(L1245), `cloud_fail`×1(L1106), `cloud_ok`×1(L1102), `creating_backup`×2(L1144), `cross`×1(L1089), `delayed_scheduled`×1(L1121), `encrypted_note`×1(L682), `encrypted_restore`×1(L926), `error_processing`×2(L1265), `group_created`×1(L858), `hash_mismatch`×1(L962), `hours`×1(L1245), `interval`×1(L1245), `interval_set`×1(L1242), `invalid_interval`×1(L1249), `invalid_time`×1(L1115), `no_backups_found`×4(L1071), `no_files`×1(L1043), `not_backup_file`×3(L909), `processing`×4(L1073), `reply_to_backup`×2(L1197), `restore_error`×1(L1051), `restore_with_usage`×1(L1216), `restored`×1(L1030), `restoring`×1(L937), `select_backup`×1(L1187), `tip_restore`×1(L676), `unknown_arg`×1(L1141), `wrong_password`×1(L949)

### Хардкод HTML-текстов в файле (14 строк с разметкой; f-строки показаны с `{…}`)

- L116: `<tg-emoji emoji-id="5426958067763804056">⏳</tg-emoji>`
- L117: `<tg-emoji emoji-id="5118861066981344121">✅</tg-emoji>`
- L118: `<tg-emoji emoji-id="5388785832956016892">❌</tg-emoji>`
- L119: `<tg-emoji emoji-id="5409235172979672859">⚠️</tg-emoji>`
- L120: `<tg-emoji emoji-id="5332654441508119011">⚙️</tg-emoji>`
- L121: `<tg-emoji emoji-id="5326015457155620929">🧳</tg-emoji>`
- L122: `<tg-emoji emoji-id="5399898266265475100">📦</tg-emoji>`
- L123: `<tg-emoji emoji-id="5332600281970517875">🔄</tg-emoji>`
- L124: `<tg-emoji emoji-id="5447644880824181073">🔐</tg-emoji>`
- L125: `<tg-emoji emoji-id="5359954476607521990">☁️</tg-emoji>`
- L126: `<tg-emoji emoji-id="5380186498827373381">🗑️</tg-emoji>`
- L127: `<tg-emoji emoji-id="5411192149058289173">☁️</tg-emoji>`
- L679: `<blockquote><b>SHA256: </b><code>{…}</code></blockquote>`
- L1107: `\n<code>{…}</code>`

### Маркеры дизайна (подсчёт по исходнику)

`parse_mode\s*=\s*"html"`×37, `<blockquote`×1, `<tg-emoji`×12, `Button\.inline`×2, `event\.answer\(`×8, `alert\s*=\s*True`×5

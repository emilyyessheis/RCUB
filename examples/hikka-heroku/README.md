# Hikka/Heroku примеры: loader/validators/utils

Синтетические модули по audit_full/08-hikka-loader.md +
10-heroku.md. Положить в `modules_loaded/` (или `.iload` ответом
на файл):

- `hikka_example.py` — относительные импорты (`from .. import
  loader, security, utils`), `@loader.tds`, strings/strings_ru/
  strings_ua + external_strings + prefix-группы, ModuleConfig с
  валидаторами Series/Choice/RegExp/TelegramID/Integer/Float/
  Boolean, `@loader.placeholder`, watcher/inline/callback
  handlers, `ru_doc/en_doc`. Команда: `.hikkacheck a | b`.
- `heroku_example.py` — абсолютные импорты (`from heroku import
  loader, validators, geek`, `heroku.inline.utils`,
  `heroku.log.HerokuException`, `heroku.main.heroku`), тройная
  форма ModuleConfig вперемешку с ConfigValue,
  MultiChoice/Emoji/Link/Hidden/Union, allmodules
  add_alias/dispatch/register_module. Команда: `.herokucheck`
  (алиас `.hchk`, динамический модуль даёт `.dynmod`).

## Синтетический тест

```sh
python3 examples/hikka-heroku/test_synthetic.py
```

Поднимает настоящий sidecar (SIDECAR_PY из `src/pymodules.rs`,
compats из `src/compats`) во временной папке, грузит оба примера,
дёргает `.hikkacheck a | b`, `.herokucheck`, `.hchk`, `.dynmod`
и проверяет, что все внутренние проверки модулей `=True`.
Telegram/сеть не нужны; action-RPC отвечает `RCUB_NO_CLIENT`,
как Rust без ActionHandler.

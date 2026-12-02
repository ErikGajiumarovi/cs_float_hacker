# Floatcraft

[![CI](https://github.com/ErikGajiumarovi/cs_float_hacker/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/ErikGajiumarovi/cs_float_hacker/actions/workflows/ci.yml)
[![CD](https://github.com/ErikGajiumarovi/cs_float_hacker/actions/workflows/release.yml/badge.svg?branch=main)](https://github.com/ErikGajiumarovi/cs_float_hacker/actions/workflows/release.yml)

Нативное desktop-приложение для расчёта CS2 trade-up контрактов: React UI в
Tauri WebView и Rust-ядро с последовательной IEEE-754 `f32` математикой.
Приложение не запускает localhost-сервер, не требует Docker и не отправляет
пользовательские данные на собственный backend.

## Установка и запуск для разработки

Нужны Rust 1.96+, Node 22+ и системные prerequisites Tauri для вашей ОС.

```bash
cd frontend
npm ci
npm run tauri:dev
```

Сборка production-пакета для текущей платформы:

```bash
cd frontend
npm run tauri:build
```

## Что работает локально

- В режиме «Хочу получить» можно подобрать контракт под точный float,
  верхнюю границу или диапазон и открыть подобранные десять предметов в симуляторе.
- В режиме «У меня есть предметы» можно заполнять слоты в любом порядке.
  Симулятор показывает диапазоны шансов и float для исходов выбранных коллекций.
  Когда указаны все десять предметов и их float, он автоматически рассчитывает
  точный прогноз с последовательной арифметикой `float32`.
- Оба режима поддерживают обычные предметы и StatTrak™. Для каждого типа
  доступны совместимые предметы и исходы. При переключении типа введённые
  слоты сохраняются в своём черновике.
- Встроенный fallback-каталог: UI и расчёты открываются без сети.
- SQLite в системной папке данных приложения: настройки, evidence-backed
  regression contracts, активный catalog snapshot, sync state и журнал
  синхронизаций; старые JSON импортируются однократно.
- Версионированный полный каталог: обновляется в фоне, атомарно переключается
  только после успешной проверки, а последняя валидная версия сохраняется.
- UI проверяет обновления через подписанные GitHub Releases. Скачивание и
  перезапуск всегда подтверждает пользователь.

## Сеть и Steam Market

По умолчанию live Steam Market включён в настройках, но перед первым запросом
приложение показывает предупреждение и требует подтверждения. Provider не
использует Steam key, cookie или авторизацию; он читает публичную SSR-разметку,
кэширует результаты, ограничивает частоту запросов и работает только во время
построения плана. Один план ограничен 20 HTTP-запросами и 30 секундами; при
таймауте или ошибке он всё равно возвращает local `ideal_math` с явной причиной.

В результате подбора видны цены с комиссией и ссылки на проверенные лоты.
Если в ответе Steam не хватает предметов для всего контракта, сеть недоступна
или Market выключен, приложение показывает причину и рассчитывает нужные
float для недостающих предметов. Уже введённые предметы участвуют в обоих
расчётах. Market можно отключить в интерфейсе в любой момент.

## Данные и восстановление

SQLite использует WAL, foreign keys, транзакционные миграции и проверку
целостности при старте. Перед миграцией создаётся резервная копия. Полные
каталоги хранятся как versioned snapshot в системной папке данных приложения,
а встроенный каталог остаётся безопасным fallback. GitHub commit resolution
использует ETag, поэтому неизменившиеся upstream snapshots не скачиваются снова.

## Проверки

```bash
cargo test --locked
cd frontend && npm test && npm run build
cargo check --manifest-path frontend/src-tauri/Cargo.toml
```

Для проверки текущих лотов без запуска приложения выполните
`./scripts/smoke-steam-market.sh`. Флаг `--stattrak` выбирает вариант StatTrak.
Команда читает публичные страницы Steam и проверяет подбор десяти разных
лотов AK-47 | Cartel с ценой, точным float и ссылкой осмотра.
При недоступном Market или неполной корзине команда завершается с ошибкой.

GitHub Actions выполняет эти проверки на PR и после merge в `main`. Успешный
CI на `main` автоматически создаёт tag `vX.Y.Z` только для новой версии,
собирает и подписывает macOS ARM и Windows x64, проверяет updater manifest и
публикует stable GitHub Release. Обычный merge без version bump CD пропускает.

## Ограничения public beta

Updater-артефакты криптографически подписаны отдельным ключом, чей private key
хранится только в GitHub Actions environment secret. Однако public beta не
notarized Apple и не имеет Windows code-signing certificate: Gatekeeper или
SmartScreen могут потребовать ручного подтверждения установки. Для production
релиза понадобятся Apple Developer notarization и Windows signing certificate.

Подробности источников каталога — в [data/SOURCES.md](data/SOURCES.md).

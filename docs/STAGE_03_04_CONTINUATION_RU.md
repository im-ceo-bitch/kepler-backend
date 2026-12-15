# Stage 03–04 — продолжение переноса, не акт приёмки

База: `kepler-backend-stage-03-04-rust-candidate.zip`. Stage 05 не начат. Production Worker, старые deployment workflows и базы не изменены. Новый runtime — Rust; служебные Python, SQL, JSON, YAML, shell — только QA и конфигурация.

## Новые операции

- Смена пароля с проверкой существующего хеша, сессии, актуальной версии учётных данных и секрета устройства в одной транзакции; отзыв остальных сессий и security proofs.
- Назначение основного устройства, повторная авторизация паролем, proof на 10 минут; старые proofs аннулируются. Применение proof в сценариях замены контактов ещё не перенесено.
- Email recovery start/confirm: PBKDF2 OTP, 5 попыток, 5 созданий/час, 10 минут, контроль актуального подтверждённого email, атомарное потребление challenge, отзыв всех сессий и proofs, снятие primary. Resend transport написан, внешняя отправка заблокирована PRODUCTION_READY=false. В кандидатной версии шаблоны RU/EN; другие языки не перенесены. Confirm доступен только с локальной синтетической БД; production не включать. Никакие реальные письма не отправлялись.
- Flight calendar: существующие таблицы, пассажирская сигнатура, cabin, диапазон 370 дней, чтение непросроченных наблюдений, staff-published fares, минимумы и 6 suggestions.
- Published resolve: только опубликованные непросроченные пары или отдельные outbound/return, маршрут, валюта, порядок дат, цена для 1–9 путешественников. Без внешнего запроса.
- Storefront board: опубликованные прямые рейсы и baseline на 2 путешественников из open-jaw или независимых однонаправленных предложений. Даты фактической поездки проверяются при resolve.

## Проверки

В текущей среде исполнялись Python/SQLite, не Rust. 18/18 ZIP, 18/18 identity SQL, 10/10 login SQL, 9/9 device security SQL, 9/9 flight SQL, 24/24 new SQL = 70 SQLite и 18 ZIP. 121 route fixtures / 484 статических сравнений. 663 файла из 3 архивов повторно проверены. Дополнительные Rust unit и local HTTP smoke добавлены в CI, но не запускались. Cargo/rustc отсутствуют; DNS static.rust-lang.org не разрешается. Нет Cargo.lock, Clippy, WASM и workerd results. Нельзя считать код компилируемым или production-ready до CI. Проверки SQL не доказывают идентичность D1 batch и runtime.

## Остаток Stage 03–04

Stage 03: из 44 литеральных account paths 9 имеют Rust-кандидат (включая отключённую отправку recovery), 35 без реализации; отдельно динамический отзыв сессии и 6 aliases. Остались регистрация и активация, booking proof, вход/регистрация/смена контактов через OTP, Apple/Google OAuth/JWKS/nonce/replay, unlink/link, primary recovery, staff login/recovery, legacy session reconciliation, profile/public card/friends/wallet. Нельзя считать Stage 03 завершённым. Точная миграция контрактов, нормализация email, CPU/rate limit и остальные locale templates требуют приёмки. R2 документы — Stage 07.

Stage 04: из 11 записей инвентаря 5 имеют Rust-кандидат (detail, recommendations, calendar, resolve, storefront), 6 остаются без обработчиков; некоторые записи — целые namespaces, а не одиночные маршруты. IGNA search, Travelpayouts/Aviasales, FlightHub, FIDS, curated admin, публикация и charter/bot imports, cache lifecycle и flight monitoring ещё не завершены. AeroDataBox transport остаётся закрыт. Rust parity 70 ранее сформированных oracle cases и новые Rust tests ожидают CI. Не переключать клиентские флаги и production.

## Установка

Полный snapshot для отдельной review-ветки, не архив для автоматического ingestion. Сохраняет прошлые этапы. Обновлены trusted QA scripts. Проверить Cargo.lock и запустить полный Quality Gate; не ослаблять тесты для зелёного результата. Stage 05 не начинать до закрытия оставшихся контрактов и реальной приёмки Stage 02–04.

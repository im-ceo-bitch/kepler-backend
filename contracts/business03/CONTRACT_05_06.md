# Передача интерфейса 05–06

## Мобильное приложение

GET /api/business/v1/organizations/{org}/ops/providers/{booking}. Те же заголовки, что в 02. Доступ у owner, admin и operator. Viewer не получает эти сведения. Поля в data — service, provider, state, attempt, valid_until (секунды UTC или null). Пустой список означает отсутствие связанных заданий. Не показывать его как подтверждение. Не помещать в Swift служебные ключи, команды или адреса платёжного шлюза. До подключения интеграций не менять AppConfig.

## Внутренний API

POST /internal/kepler/v1/{action}, JSON до 16384 байтов. В теле каждого запроса environment равен sandbox. Доступ через X-Provider, X-Timestamp (целые секунды Unix, допустимое отклонение 120 секунд), X-Signature (HMAC-SHA256, base64url без заполнения). Вход для подписи — UTF-8 строка kepler-bridge-v1, sandbox, action, X-Provider, X-Timestamp, разделённые LF, затем LF и точные байты JSON. Разные ключи KB_KEY_<ИМЯ В ВЕРХНЕМ РЕГИСТРЕ> длиной от 32 байт. Повтор одного event с идентичным телом допустим, иное тело с тем же идентификатором отклоняется. Для claim не повторять запрос вслепую, он может выдать другое задание. Тестовый клиент в scripts/smoke_business56.py.

| action | Источник | Назначение |
|---|---|---|
| rates | catalog | org, terms, tier, revision, expires, card из 04. Только verified |
| claim | конкретный адаптер | Возвращает job или null, lease, expires и attempt |
| event | тот же адаптер | event, job, lease, booking_id, tenant, terms, outcome, reference. Для available нужен until. Для allocated нужен travel и сверенные поля из теста |
| observe | ignav, aviasales, centrum, uzbekistan, flynas | origin, destination, date (YYYY-MM-DD UTC), flight, amount (центы USD), currency, observed. Направления между 9 аэропортами Узбекистана и JED/MED в обе стороны, до 60 дней |
| monitor | catalog | origin, destination, date. До 100 свежих наблюдений по возрастанию цены. bookingAllowed=false |
| archive | maintenance | org и внутренний file. Копирует вложение из kb_files в закрытый PASSPORTS, проверяет байты чтением, не удаляет исходник |
| tick | maintenance | Обработка просроченных задач, удаление старых наблюдений, отметка пятиминутного интервала |

Статусы ready, leased, ok, failed, expired, review относятся к конкретной задаче. Наличие статуса ok по одной услуге не подтверждает весь заказ. При 409 проверить контекст, аренду, ревизию и ранее принятый ответ. При 503 остановить обработку до проверки конфигурации. Для реальных внешних вебхуков нужен адаптер верификации исходного формата и сверки с источником. Тестовые запросы не заменяют исходные вебхуки поставщика.

// The provider never needs a booking proof, card number or document ID to
// calculate a quote. This narrow text filter is additional defence. Trip
// records, wallet content and the itinerary are never part of the model schema.
const blocked = [
  // Common contacts, the displayed one-time pairing code and bare device
  // grants. Avoid treating ordinary twelve-letter words as compact codes.
  /(?:^|[^a-z0-9])(?:[a-hj-np-z2-9]{4}(?:-[a-hj-np-z2-9]{4}){2}|(?=[a-hj-np-z2-9 ]{0,13}[2-9])[a-hj-np-z2-9]{4}(?: ?[a-hj-np-z2-9]{4}){2}|[a-z0-9_-]{43})(?![a-z0-9])/iu,
  /(?:код привязки|код подключения|pairing code|device code)[\s:=]{1,8}[a-hj-np-z2-9]{4}(?:[ -]?[a-hj-np-z2-9]{4}){2}(?![a-z0-9])/iu,
  /\+\s*\p{Nd}(?:[ ().-]{0,3}\p{Nd}){7,14}/u,
  /(?:^|[^\p{Nd}])\p{Nd}{10,12}(?!\p{Nd})/u,
  /(?:телефон|phone|mobile|whatsapp|هاتف|telefon)[\s:=+()-]{0,8}\p{Nd}(?:[ ().-]{0,3}\p{Nd}){6,14}/iu,
  /\bIUM-[0-9]{4}-[A-Z2-9]{7}\b/iu,
  /\b[A-Z]{1,2}[ -]?\p{Nd}{7,9}(?!\p{Nd})/iu,
  /\b(?:bearer\s+[\w.-]{15,}|sk-[\w-]{18,})/iu,
  /(?:\b(?:cvv2?|cvc2?|otp)|код из смс|смс код|код подтверждения|verification code|one.time code|رمز التحقق|tasdiqlash kodi|тасдиқлаш коди|doğrulama kodu|kode verifikasi|kod pengesahan)\s*[:=\-]?\s*\p{Nd}(?:[ -]?\p{Nd}){2,7}(?!\p{Nd})/iu,
  /(?:паспорт|passport|pasport|جواز|pasaport|paspor)[^\n]{0,18}\p{Nd}{5,}/iu
]
export function containsPrivateInput(value) {
  if(typeof value !== 'string') return false
  const text = value.normalize('NFKC')
    .replace(/[\p{Bidi_Control}\u00ad\u200b-\u200d\u2060\ufeff]/gu,'')
    .replace(/[\u2010-\u2015\u2212]/gu,'-').replace(/[\t\r\n\p{Zs}]/gu,' ')
  // Avoid expensive e-mail scans on every non-contact catalogue row.
  if(text.includes('@') && /[^\s@]{1,128}@[^\s@.]+\.[^\s@.]+/u.test(text)) return true
  const withoutDates = text.replace(/\b20[0-9]{2}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12][0-9]|3[01])\b/gu,'.')
  return blocked.some(rule=>rule.test(text)) || /\p{Nd}(?:[ .-]{0,3}\p{Nd}){12,18}/u.test(withoutDates)
}
export function privateConversation(turn) {
  if(turn.messages?.some(m=>containsPrivateInput(m.text))) return true
  if(typeof turn.travel?.context !== 'string') return false
  // The UUID of a legitimate draft may itself contain long groups of digits.
  // Only raw, free-form filters can contain private input here.
  try { return containsPrivateInput(JSON.parse(turn.travel.context)?.hotelName) }
  catch { return true }
}
export const companionRules = 'The planning draft is not an active booking. You do not receive the personal trip schedule, live travel status or documents. For a question about an existing trip (including tomorrow’s actual programme), point to My trip in the app in the user’s language. Do not create or change a draft to answer such a question. For a permit, visa, prayer time or ritual interpretation, direct the traveller to current official guidance or a qualified adviser. A support draft does not send anything.'

"""Guest and signed-in support are strictly scoped to the recipient's grant."""
from secrets import token_hex


def verify_family_care(call, owner, other, booking):
    guest = token_hex(32)
    access = dict(rights=['status'], duration='trip', locationPaused=False)
    invite = call('issue', owner, bookingID=booking, adult=True, access=access, requestKey=token_hex(32))
    pending = call('accept', device=guest, adult=True, code=invite['code'],
                   revision=invite['item']['revision'])['item']
    target = dict(id=pending['id'], revision=pending['revision'])
    question = dict(requestKey=token_hex(32), name='Ilyas', contact='', message='Can you help?',
                    language='en', shareName=True, shareStatus=True, shareDates=False)
    call('care', device=guest, **target, care=question, error='ACCESS_DENIED')
    call('confirm', owner, **target, code=pending['verificationCode'])
    call('care', other, **target, care=question, error='WRONG_RECIPIENT')
    call('care', owner, **target, care=question, error='WRONG_RECIPIENT')
    call('care', device=guest, id=pending['id'], care=question, error='ACCESS_CHANGED')
    for change in [dict(bookingID=booking), dict(latitude=2), dict(message=' '), dict(name='A\nB'),
                   dict(contact='not-an-email'), dict(shareName=1)]:
        call('care', device=guest, **target, care=question | change, error='INVALID_REQUEST')
    call('care', device=guest, **target, care=question | dict(shareDates=True), error='ACCESS_DENIED')
    for _ in range(2):
        assert call('care', device=guest, **target, care=question) == {'ok': True}
    call('care', device=guest, **target, care=question | dict(message='Another question'), error='ACCESS_CHANGED')

    # After a guest upgrade the old device can no longer post. No new invitation required.
    call('upgrade', other, guest)
    call('care', device=guest, **target, care=question, error='WRONG_RECIPIENT')
    personal = dict(question, requestKey=token_hex(32), contact='reply@example.org', shareName=False, shareStatus=False)
    assert call('care', other, **target, care=personal) == {'ok': True}
    route = dict(access, rights=['route'])
    changed = call('update', owner, **target, access=route, paused=False)['item']
    call('care', other, **target, care=question, error='ACCESS_CHANGED')
    target.update(revision=changed['revision'])
    call('care', other, **target, care=question, error='ACCESS_DENIED')
    for _ in range(4):
        dated = dict(personal, requestKey=token_hex(32), contact='+998901234567', shareDates=True)
        assert call('care', other, **target, care=dated) == {'ok': True}
    assert call('care', other, **target, care=dated) == {'ok': True}
    call('care', other, **target, care=dict(dated, requestKey=token_hex(32)), error='RATE_LIMITED')
    paused = call('update', owner, **target, access=route, paused=True)['item']
    target.update(revision=paused['revision'])
    call('care', other, **target, care=personal, error='ACCESS_DENIED')
    call('revoke', owner, **target)
    call('care', other, **target, care=personal, error='ACCESS_DENIED')
    print('PASS: scoped guest and account Care, opt-in context, replays, quota, edits, pause and revocation')

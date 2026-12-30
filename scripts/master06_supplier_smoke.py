"""Bilateral supplier flow for the isolated, compiled Worker smoke only."""
import base64
import hashlib
import json
from datetime import date
from uuid import uuid4

from master02_partners_smoke import fixture_pdf
from master06_keys import Key
import master06_plan_smoke


def identifier():
    return str(uuid4())


def terms(amount):
    origin = date(1970, 1, 1)
    return dict(number='M06-USD-50', kind='quota', unit='room_night', currency='USD',
                startDay=(date(2025, 1, 1) - origin).days, endDay=(date(2030, 12, 31) - origin).days,
                paymentDays=14, releaseDays=7, tariffMinor=amount, quota=50,
                conditions='Мекка · مكة. Список гостей до 17:30.')


class Party:
    def __init__(self, call, path, headers):
        self.call, self.path, self.headers = call, path + '/suppliers', headers
        self.org = path.rsplit('/', 1)[1]
        page = self.get()
        assert page['ok'] and page['owner'] and page['org'] == self.org
        self.slug, self.uid, self.key = page['slug'], page['uid'], Key()

    def get(self, suffix='', status=200):
        return self.call('GET', self.path + suffix, headers=self.headers, status=status)

    def post(self, suffix, command, status=200):
        result = self.call('POST', self.path + suffix, command, self.headers, status=status)
        if status == 200:
            assert result['ok'] and result['uid'] == self.uid and result['org'] == self.org
            assert result['card']['revision'] == len(result['events'])
            events = [e for e in result['events'] if e['id'] == command['id']]
            assert len(events) == 1 and events[0]['actor'] == self.uid
            assert events[0]['org'] == self.org and events[0]['action'] == command['action']
        return result

    def invite(self, other, title, side='agency'):
        command = dict(action='invite', id=identifier(), side=side, targetSlug=other.slug,
                       title=title, component='hotel', publicKey=self.key.public)
        result = self.post('', command)
        card = result['card']
        assert card['id'] == command['id'] and card['state'] == 'invited'
        assert card['inviter'] == self.org and card[side]['id'] == self.org
        assert card['revision'] == 1 and result['myKey'] == self.key.public
        assert self.post('', command)['card'] == card
        assert any(x['id'] == card['id'] for x in other.get()['items'])
        return Thread(result)


class Thread:
    def __init__(self, result):
        self.detail = result
        self.id = result['card']['id']
        self.path = '/' + self.id

    @property
    def card(self):
        return self.detail['card']

    @property
    def latest(self):
        return self.detail['editions'][-1]

    def command(self, action, **fields):
        return dict(dict(id=identifier(), revision=self.card['revision'], action=action), **fields)

    def post(self, party, action, status=200, **fields):
        command = self.command(action, **fields)
        previous = self.card['revision']
        result = party.post(self.path, command, status)
        if status == 200:
            self.detail = result
            assert self.card['id'] == self.id and self.card['revision'] == previous + 1
            assert self.card['version'] == len(result['editions'])
        return command

    def accepted(self, party, agency, supplier, expected, version, **source):
        self.post(party, 'accept')
        edition = self.latest
        assert self.card['state'] == 'accepted' and self.card['version'] == version
        assert edition['version'] == version and edition['accepted']
        assert not edition.get('agencySignature') and not edition.get('supplierSignature')
        assert edition['terms'] == expected
        for side, p in [('agency', agency), ('supplier', supplier)]:
            assert edition[side + 'Signer'] == dict(id=p.org, slug=p.slug, owner=p.uid,
                                                    key=p.key.public, name=self.card[side]['name'])
        proposer = supplier.org if party == agency else agency.org
        assert edition['proposer'] == proposer
        challenge = edition['challenge']
        metadata = dict(importID=None, importRevision=None, pdfSHA256=None)
        metadata.update(source)
        assert json.loads(challenge) == dict(
            domain='iumrah.business.supplier.v1', agreementID=self.id, version=version, component='hotel',
            title=self.card['title'], agency=edition['agencySigner'], supplier=edition['supplierSigner'],
            terms=expected, proposer=proposer, acceptID=self.detail['events'][-1]['id'], **metadata)
        return challenge

    def countersign(self, first, second, challenge, previous):
        version = self.card['version']
        first_sig = first.key.sign(challenge)
        command = self.post(first, 'sign', version=version, signature=first_sig)
        assert self.card['state'] == 'accepted' and self.card['activeVersion'] == previous
        assert first.post(self.path, command)['card'] == self.card
        self.post(first, 'sign', 409, version=version, signature=first_sig)
        second_sig = second.key.sign(challenge)
        self.post(second, 'sign', version=version, signature=second_sig)
        assert self.card['state'] == 'active' and self.card['activeVersion'] == version
        assert self.latest['challenge'] == challenge
        assert first.get(self.path)['editions'] == self.detail['editions']
        for actor, signature in [(first, first_sig), (second, second_sig)]:
            field = 'agencySignature' if self.card['agency']['id'] == actor.org else 'supplierSignature'
            assert self.latest[field] == signature and actor.key.verify(challenge, signature)


def exercise(call, org, a, b, uid, hotel_org):
    fixture = '/__test/supplier-fixture'
    assert call('POST', fixture, dict(uid=uid, verify=False), a)['ok']
    base = org.rsplit('/', 1)[0]
    agency = Party(call, org, a)
    supplier = Party(call, base + '/' + hotel_org, b)
    third = Party(call, base + '/fixture-third', b)
    assert agency.slug == 'native-travel' and supplier.slug == 'test-hotel'
    assert supplier.uid == uid and third.uid == uid and agency.uid != uid
    def ledger():
        snapshots = []
        for party in [agency, supplier, third]:
            finance = call('GET', party.path.removesuffix('/suppliers') + '/finance', headers=party.headers)
            assert finance['org'] == party.org and finance['owner']
            snapshots.append((finance['revision'], finance['totals'], finance['entries']))
        return snapshots
    before = ledger()
    call('GET', supplier.path, headers=a, status=403)
    call('GET', agency.path, headers=b, status=403)
    invalid_key = base64.urlsafe_b64encode(b'\x04' + bytes(64)).rstrip(b'=').decode('ascii')
    agency.post('', dict(action='invite', id=identifier(), side='agency', targetSlug=supplier.slug,
                         component='hotel', title='Invalid key', publicKey=invalid_key), 422)
    withdrawn = agency.invite(supplier, 'Cancelled')
    withdrawn.post(agency, 'withdraw')
    assert withdrawn.card['state'] == 'withdrawn'
    withdrawn.post(supplier, 'join', 409, publicKey=supplier.key.public)
    declined = supplier.invite(agency, 'Declined', 'supplier')
    declined.post(agency, 'decline')
    assert declined.card['state'] == 'declined'

    deal = agency.invite(supplier, 'Мекка · 50 номеров')
    third.get(deal.path, 404)
    assert not any(x['id'] == deal.id for x in third.get()['items'])
    deal.post(supplier, 'join', publicKey=supplier.key.public)
    assert deal.card['state'] == 'open' and deal.detail['myKey'] == supplier.key.public
    message = 'Подтвердите наличие 50 номеров.'
    cmd = deal.post(agency, 'message', text=message)
    assert supplier.get(deal.path)['events'][-1]['text'] == message
    agency.post(deal.path, dict(cmd, text='Changed same ID'), 409)
    deal.post(supplier, 'message', 409, text='Concurrent', revision=2)
    deal.post(agency, 'request', text='Запрос тарифа на 50 номеров · USD')
    assert deal.card['state'] == 'requested'
    deal.post(supplier, 'offer', terms=terms(16000))
    assert deal.card['version'] == 1 and deal.card['state'] == 'offered'
    deal.post(supplier, 'accept', 409)
    deal.post(agency, 'offer', terms=terms(15000))
    deal.post(agency, 'accept', 409)
    challenge = deal.accepted(supplier, agency, supplier, terms(15000), 2)
    assert not deal.detail['canSign']
    deal.post(agency, 'sign', 409, version=2, signature=agency.key.sign(challenge))
    assert call('POST', fixture, dict(uid=uid, verify=True), a)['ok']
    assert agency.get(deal.path)['canSign'] and supplier.get(deal.path)['canSign']
    call('POST', agency.path + deal.path, deal.command('sign', version=2, signature=agency.key.sign(challenge)), b, 403)
    deal.post(agency, 'sign', 422, version=2, signature=supplier.key.sign(challenge))
    deal.post(agency, 'sign', 422, version=2, signature=agency.key.sign(challenge + ' '))
    deal.countersign(agency, supplier, challenge, 0)
    assert not deal.detail['editions'][0]['accepted']
    original = deal.latest
    state = master06_plan_smoke.initial(call, org, a, deal.id)
    deal.post(supplier, 'offer', terms=terms(17000))
    assert deal.card['activeVersion'] == 2
    renewed = deal.accepted(agency, agency, supplier, terms(17000), 3)
    deal.post(agency, 'sign', 422, version=3, signature=original['agencySignature'])
    deal.countersign(supplier, agency, renewed, 2)
    assert deal.detail['editions'][1] == original
    master06_plan_smoke.updated(call, org, a, deal.id, state)
    import master07_supply_smoke
    master07_supply_smoke.exercise(call,org,a,b,agency,supplier,third,deal.id,state)
    exercise_import(call, org, a, agency, supplier, third)
    after = ledger()
    # Confirmed and cancelled orders invalidate the buyer's liability totals.
    # Once all test orders are cancelled the amounts and entries must match.
    assert after[0][0] > before[0][0] and after[1:] == before[1:]
    assert after[0][1:] == before[0][1:], 'A supplier negotiation must never move money'
    print('PASS supplier invitations, access, RFQ, revisions, exact two-party signatures and original PDF')


def exercise_import(call, org, a, agency, supplier, third):
    directory = org + '/partners'
    partner = directory + '/' + identifier()
    local_id = identifier()
    contract = partner + '/contracts/' + local_id
    pdf = fixture_pdf()
    digest = hashlib.sha256(base64.b64decode(pdf, validate=True)).hexdigest()
    original = dict(terms(22500), number='M06-PDF-01')
    private = dict(original, revision=0, partnerRevision=1, archived=False)
    conditions = private.pop('conditions')
    company = dict(name='M06 hotel', kind='hotel', revision=0, archived=False, contact='Reservations')
    assert call('PUT', partner, company, a)['revision'] == 1
    assert call('PUT', contract, dict(private, pdf=pdf), a)['revision'] == 1

    def local():
        return next(row for row in call('GET', directory, headers=a)['contracts'] if row['id'] == local_id)

    assert not local().get('importShared')
    exchange = supplier.invite(agency, 'Shared original', 'supplier')
    exchange.post(agency, 'join', publicKey=agency.key.public)
    exchange.post(agency, 'import', 409, importID=local_id, importRevision=2, conditions=conditions)
    exchange.post(agency, 'import', importID=local_id, importRevision=1, conditions=conditions)
    assert exchange.latest['terms'] == original and exchange.latest['pdfSHA256'] == digest
    assert exchange.latest['importID'] == local_id and exchange.latest['importRevision'] == 1
    assert local()['importShared'] and not local().get('confirmedVersion')
    document = exchange.path + '/pdf/1'
    third.get(document, 404)
    shared = supplier.get(document)
    assert shared['version'] == 1 and shared['pdf'] == pdf and shared['sha256'] == digest
    challenge = exchange.accepted(supplier, agency, supplier, original, 1, importID=local_id,
                                  importRevision=1, pdfSHA256=digest)
    exchange.countersign(agency, supplier, challenge, 0)
    from verify_supplier_edition import verify
    args = exchange.id, 1, agency.key.public, supplier.key.public, base64.b64decode(pdf)
    assert verify(exchange.latest, *args) == hashlib.sha256(challenge.encode()).hexdigest()
    for changed in [dict(exchange.latest, terms=dict(original, tariffMinor=1)),
                    dict(exchange.latest, challenge=challenge+' ')]:
        try:
            verify(changed, *args)
        except ValueError:
            pass
        else:
            raise AssertionError('Invalid evidence verified')
    confirmed = local()
    assert confirmed['agreementID'] == exchange.id and confirmed['confirmedVersion'] == 1

    # A private correction must never acquire the signatures on the old terms.
    assert call('PUT', contract, dict(private, revision=1, tariffMinor=31000), a)['revision'] == 2
    edited = local()
    assert edited['tariffMinor'] == 31000 and not edited.get('confirmedVersion')
    assert not edited.get('agreementID')
    assert supplier.get(document) == shared
    assert supplier.get(exchange.path)['editions'][0] == exchange.latest
    exchange.post(agency, 'end')
    assert exchange.card['state'] == 'ended'
    exchange.post(supplier, 'message', 409, text='Closed conversation')

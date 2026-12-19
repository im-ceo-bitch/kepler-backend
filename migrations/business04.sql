-- HOTELS_DB. Trusted import only. No endpoint writes supplier prices.
CREATE TABLE IF NOT EXISTS kb_rates(
 org TEXT NOT NULL REFERENCES kb_org(id), terms TEXT NOT NULL, tier TEXT NOT NULL CHECK(tier IN('economy','standard','comfort','luxury')),
 revision INTEGER NOT NULL CHECK(revision>0), expires INTEGER NOT NULL,
 data TEXT NOT NULL CHECK(json_valid(data)), PRIMARY KEY(org,terms,tier)
);
CREATE TRIGGER IF NOT EXISTS kb_rate_version BEFORE UPDATE ON kb_rates
 WHEN NEW.revision<=OLD.revision OR NEW.org!=OLD.org OR NEW.terms!=OLD.terms OR NEW.tier!=OLD.tier
 BEGIN SELECT RAISE(ABORT,'new rate revision required'); END;

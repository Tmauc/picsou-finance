-- Enrich offline merchant knowledge base with additional common FR/EU brands and aliases
-- (Picnic, Zooplus, PayPal, Swile, Tricount, Sumeria, Claude, GitHub, Proton, OVHcloud,
-- insurers, Freebox, iCloud, Comutitres/Navigo).
-- SQLite counterpart: updated in `backend-rs/src/db/sqlite/seed.rs` (auto-reseeded via SEED_FINGERPRINT).

INSERT INTO merchant_brand (slug, display_name, default_category_slug, color, monogram, logo_domain) VALUES
  ('picnic',    'Picnic',    'courses',     '#E61E2A', 'P',  'picnic.app'),
  ('zooplus',   'Zooplus',   'shopping',    '#008A3C', 'Z',  'zooplus.fr'),
  ('paypal',    'PayPal',    'shopping',    '#003087', 'PP', 'paypal.com'),
  ('swile',     'Swile',     'restaurants', '#1D1D1B', 'S',  'swile.co'),
  ('tricount',  'Tricount',  'loisirs',     '#00A98F', 'T',  'tricount.com'),
  ('sumeria',   'Sumeria',   'loisirs',     '#1D1D1B', 'S',  'sumeria.eu'),
  ('anthropic', 'Claude',    'abonnements', '#D97757', 'C',  'claude.ai'),
  ('github',    'GitHub',    'abonnements', '#1D1D1B', 'GH', 'github.com'),
  ('proton',    'Proton',    'abonnements', '#6D4AFF', 'P',  'proton.me'),
  ('ovh',       'OVHcloud',  'abonnements', '#000E9C', 'OV', 'ovhcloud.com'),
  ('axa',       'AXA',       'factures',    '#00008F', 'AX', 'axa.fr'),
  ('maif',      'MAIF',      'factures',    '#E2001A', 'M',  'maif.fr'),
  ('macif',     'MACIF',     'factures',    '#004B87', 'M',  'macif.fr'),
  ('allianz',   'Allianz',   'factures',    '#003781', 'A',  'allianz.fr'),
  ('alan',      'Alan',      'sante',       '#3B5BDB', 'A',  'alan.com'),
  ('luko',      'Luko',      'logement',    '#4F46E5', 'L',  'luko.eu'),
  ('univet',    'Univet',    'sante',       '#007B8A', 'U',  'univet.fr')
ON CONFLICT (slug) DO NOTHING;

INSERT INTO merchant_alias (brand_id, pattern, match_type)
SELECT b.id, v.pattern, v.match_type
FROM (VALUES
  ('picnic',      'picnic',                 'WORD'),
  ('zooplus',     'zooplus',                'WORD'),
  ('paypal',      'paypal',                 'WORD'),
  ('swile',       'swile',                  'WORD'),
  ('tricount',    'tricount',               'WORD'),
  ('sumeria',     'sumeria',                'WORD'),
  ('sumeria',     'lydia',                  'WORD'),
  ('anthropic',   'claude',                 'WORD'),
  ('anthropic',   'anthropic',              'WORD'),
  ('github',      'github',                 'WORD'),
  ('proton',      'proton',                 'WORD'),
  ('proton',      'protonmail',             'WORD'),
  ('ovh',         'ovh',                    'WORD'),
  ('ovh',         'ovhcloud',               'WORD'),
  ('axa',         'axa',                    'WORD'),
  ('maif',        'maif',                   'WORD'),
  ('macif',       'macif',                  'WORD'),
  ('allianz',     'allianz',                'WORD'),
  ('alan',        'alan',                   'WORD'),
  ('luko',        'luko',                   'WORD'),
  ('univet',      'univet',                 'WORD'),
  -- Extra aliases for existing brands
  ('free',        'freebox',                'WORD'),
  ('free',        'free sas',               'PHRASE'),
  ('apple',       'icloud',                 'WORD'),
  ('apple',       'apple com bill',         'PHRASE'),
  ('canal-plus',  'canal+',                 'PHRASE'),
  ('disney-plus', 'disney+',                'PHRASE'),
  ('orange',      'orange france',          'PHRASE'),
  ('navigo',      'comutitres',             'WORD'),
  ('navigo',      'imagine r',              'PHRASE'),
  ('navigo',      'ile de france mobilites','PHRASE')
) AS v(slug, pattern, match_type)
JOIN merchant_brand b ON b.slug = v.slug
WHERE NOT EXISTS (
  SELECT 1 FROM merchant_alias a
  WHERE a.brand_id = b.id AND a.pattern = v.pattern AND a.match_type = v.match_type
);

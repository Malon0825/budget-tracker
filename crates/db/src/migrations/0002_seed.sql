-- Seed data: category groups and categories (PLAN §3), the goal ladder (§5.4),
-- shopping platforms (§4A.5) and the recurring tags (§4A.2, §4A.3). All editable later.

INSERT INTO category_groups (id, key, name, target_pct, sort) VALUES
  (1,  'cash_loans',    'Cash loans',            NULL, 1),
  (2,  'product_loans', 'Product loans',         NULL, 2),
  (3,  'needs',         'Needs',                 NULL, 3),
  (4,  'motorcycle',    'Motorcycle',            NULL, 4),
  (5,  'wants',         'Wants',                 NULL, 5),
  (6,  'subscriptions', 'Subscriptions',         NULL, 6),
  (7,  'family',        'Family / support',      NULL, 7),
  (8,  'savings',       'Savings & goals',       NULL, 8),
  (9,  'work',          'Work / freelance costs', NULL, 9),
  (10, 'tax',           'Tax set-aside',         NULL, 10);

INSERT INTO categories (group_id, key, name, kind, quick, sort) VALUES
  -- Cash loans
  (1, 'bank_loan',        'Bank personal loan',        'n/a', 0, 1),
  (1, 'salary_loan',      'Salary loan',               'n/a', 0, 2),
  (1, 'lending_app',      'Lending app',               'n/a', 0, 3),
  (1, 'family_loan',      'Loan from family/friends',  'n/a', 0, 4),
  (1, 'card_interest',    'Card interest & fees',      'n/a', 0, 5),
  (1, 'cash_advance',     'Card cash advance',         'n/a', 0, 6),
  -- Product loans
  (2, 'gadget_install',   'Phone/laptop installment',  'n/a', 0, 1),
  (2, 'appliance_install','Appliance installment',     'n/a', 0, 2),
  (2, 'card_install',     'Credit card installment',   'n/a', 0, 3),
  (2, 'bnpl',             'BNPL (SPayLater, Home Credit…)', 'n/a', 0, 4),
  -- Needs
  (3, 'rent',             'Rent / housing',            'need', 0, 1),
  (3, 'electricity',      'Electricity',               'need', 0, 2),
  (3, 'water',            'Water',                     'need', 0, 3),
  (3, 'internet',         'Internet',                  'need', 0, 4),
  (3, 'mobile_load',      'Mobile load',               'need', 0, 5),
  (3, 'groceries',        'Groceries',                 'need', 1, 6),
  (3, 'meal',             'Everyday meals',            'need', 1, 7),
  (3, 'commute',          'Commute fares',             'need', 0, 8),
  (3, 'medicine',         'Medicine',                  'need', 0, 9),
  (3, 'insurance',        'Insurance',                 'need', 0, 10),
  (3, 'gov_contrib',      'Government contributions',  'need', 0, 11),
  (3, 'household',        'Household supplies',        'need', 0, 12),
  -- Motorcycle (needs, except accessories)
  (4, 'fuel',             'Motorcycle fuel',           'need', 1, 1),
  (4, 'parking',          'Parking / tolls',           'need', 1, 2),
  (4, 'moto_maintenance', 'Maintenance',               'need', 0, 3),
  (4, 'moto_repair',      'Repairs',                   'need', 0, 4),
  (4, 'moto_registration','Registration & compulsory insurance', 'need', 0, 5),
  (4, 'moto_insurance',   'Comprehensive insurance',   'need', 0, 6),
  (4, 'moto_gear',        'Accessories / gear',        'want', 0, 7),
  -- Wants
  (5, 'restaurant',       'Restaurants / dates',       'want', 1, 1),
  (5, 'cinema',           'Cinema / movies',           'want', 1, 2),
  (5, 'mall_shopping',    'Mall shopping',             'want', 0, 3),
  (5, 'snacks',           'Snacks & merienda',         'want', 1, 4),
  (5, 'coffee',           'Coffee & milk tea',         'want', 0, 5),
  (5, 'food_delivery',    'Food delivery',             'want', 0, 6),
  (5, 'activities',       'Arcade / activities',       'want', 0, 7),
  (5, 'entertainment',    'Entertainment',             'want', 0, 8),
  (5, 'hobbies',          'Hobbies',                   'want', 0, 9),
  (5, 'gadgets',          'Gadgets (paid in full)',    'want', 0, 10),
  (5, 'travel',           'Travel',                    'want', 0, 11),
  (5, 'online_shop',      'Online shopping',           'want', 0, 12),
  -- Subscriptions (each is tagged need or want)
  (6, 'streaming',        'Streaming',                 'want', 0, 1),
  (6, 'software',         'Software / dev tools',      'need', 0, 2),
  (6, 'cloud',            'Cloud hosting',             'need', 0, 3),
  (6, 'gym',              'Gym',                       'want', 0, 4),
  -- Family
  (7, 'family_support',   'Support for parents/siblings', 'need', 0, 1),
  -- Savings & goals
  (8, 'emergency_fund',   'Emergency fund',            'n/a', 0, 1),
  (8, 'sinking_fund',     'Sinking funds',             'n/a', 0, 2),
  (8, 'goal_fund',        'Goal funds',                'n/a', 0, 3),
  -- Work
  (9, 'work_software',    'Software licenses',         'n/a', 0, 1),
  (9, 'work_equipment',   'Equipment',                 'n/a', 0, 2),
  (9, 'work_internet',    'Internet share',            'n/a', 0, 3),
  -- Tax
  (10, 'tax_reserve',     'Tax reserve',               'n/a', 0, 1);

INSERT INTO goal_levels (ordinal, title, description, rule_json) VALUES
  (0, 'Know your numbers', 'Log every peso for 30–60 days and enter every debt with its balance, rate, minimum and due date.', '{"days_logged":30,"all_debts_entered":true}'),
  (1, 'Never late', 'Every minimum paid on time, every due date mapped to a payroll, no new BNPL.', '{"months_no_late":2}'),
  (2, 'Starter buffer', 'About 3 weeks of essential spending in a separate, insured bank deposit. Savings rate = baseline + 1 point.', '{"buffer_weeks_essentials":3,"hold_months":1}'),
  (3, 'Stop the bleed', 'No card balance grows; new card charges paid in full each cycle; card payments at least at today''s minimum.', '{"months_on_target":2,"of_months":3}'),
  (4, 'Debt attack', 'All extra money to one debt at a time. Buffer grows to 6 weeks of take-home.', '{"clear_debts_above_monthly_bp":300,"buffer_weeks_takehome":6}'),
  (5, 'One month safe', 'Emergency fund = 1 month of essentials.', '{"months_essentials":1,"hold_months":1}'),
  (6, 'Three months safe', 'Emergency fund = 3 months; loan burden in the green band; split at or near 60/20/20.', '{"months_essentials":3,"loan_burden":"ok"}'),
  (7, 'Full fund + 50/30/20', 'Emergency fund = 6 months; savings at least 20%; sinking funds; then long-term goals.', '{"months_essentials":6,"savings_rate_bp":2000}');

INSERT INTO platforms (name) VALUES ('Shopee'), ('Lazada'), ('TikTok Shop'), ('Facebook Marketplace'), ('Other');

INSERT INTO tags (id, key, name, kind) VALUES
  (1, 'pickup_run', 'Pickup run', 'recurring'),
  (2, 'weekend_outing', 'Going out', 'recurring');

INSERT INTO tag_schedules (tag_id, weekdays, time_of_day, reminder_time, mode) VALUES
  (1, 'mon,tue,wed,thu,fri', '16:00', '18:00', 'auto_create'),
  (2, 'sat,sun', NULL, '20:00', 'suggest');

INSERT INTO settings (key, value) VALUES
  ('currency', '"PHP"'),
  ('windfall_to_goal_bp', '5000'),
  ('default_share_mode', '"mine"');

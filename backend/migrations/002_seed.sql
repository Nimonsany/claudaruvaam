-- Seed categories matching the demo
INSERT INTO categories (id, name, slug, description, sort_order) VALUES
('a1000000-0000-0000-0000-000000000001', 'Electronics', 'electronics', 'Gadgets, headphones, laptops and more', 1),
('a1000000-0000-0000-0000-000000000002', 'Kitchen', 'kitchen', 'Cookware, appliances and kitchen essentials', 2),
('a1000000-0000-0000-0000-000000000003', 'Home & Living', 'home-living', 'Home decor, towels, furniture', 3),
('a1000000-0000-0000-0000-000000000004', 'Fashion', 'fashion', 'Clothing, bags and accessories', 4),
('a1000000-0000-0000-0000-000000000005', 'Books', 'books', 'Books and reading materials', 5),
('a1000000-0000-0000-0000-000000000006', 'Local Crafts', 'local-crafts', 'Handmade Nepali crafts and products', 6)
ON CONFLICT DO NOTHING;

-- Note: Full product + seller seed will be added after admin user creation in a later migration or seed script.

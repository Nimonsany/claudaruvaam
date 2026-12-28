-- Public demo shops and products make a fresh local marketplace useful immediately.
INSERT INTO users (id, email, password_hash, full_name, role)
VALUES
    ('b1000000-0000-0000-0000-000000000001', 'himalayan-home@demo.invalid', '!', 'Himalayan Home', 'SELLER'),
    ('b1000000-0000-0000-0000-000000000002', 'kathmandu-living@demo.invalid', '!', 'Kathmandu Living', 'SELLER'),
    ('b1000000-0000-0000-0000-000000000003', 'terai-essentials@demo.invalid', '!', 'Terai Essentials', 'SELLER')
ON CONFLICT DO NOTHING;

INSERT INTO seller_profiles (id, user_id, shop_name, slug, city, district, latitude, longitude, is_verified)
VALUES
    ('c1000000-0000-0000-0000-000000000001', 'b1000000-0000-0000-0000-000000000001', 'Himalayan Home', 'himalayan-home', 'Bharatpur', 'Chitwan', 27.6833, 84.4333, true),
    ('c1000000-0000-0000-0000-000000000002', 'b1000000-0000-0000-0000-000000000002', 'Kathmandu Living', 'kathmandu-living', 'Kathmandu', 'Kathmandu', 27.7172, 85.3240, true),
    ('c1000000-0000-0000-0000-000000000003', 'b1000000-0000-0000-0000-000000000003', 'Terai Essentials', 'terai-essentials', 'Butwal', 'Rupandehi', 27.7006, 83.4532, true)
ON CONFLICT DO NOTHING;

INSERT INTO products (seller_id, category_id, title, slug, short_description, price, compare_at_price, stock, is_featured)
VALUES
    ('c1000000-0000-0000-0000-000000000001', 'a1000000-0000-0000-0000-000000000001', 'Wireless Headphones', 'wireless-headphones', 'Rich sound from a local seller.', 2999, 3999, 25, true),
    ('c1000000-0000-0000-0000-000000000002', 'a1000000-0000-0000-0000-000000000001', 'Wireless Earbuds', 'wireless-earbuds', 'A pocket-sized everyday listening companion.', 1899, 2499, 25, true),
    ('c1000000-0000-0000-0000-000000000002', 'a1000000-0000-0000-0000-000000000001', 'Everyday Laptop 14-inch', 'everyday-laptop-14-inch', 'A practical daily laptop from a Kathmandu shop.', 54999, 59999, 25, true),
    ('c1000000-0000-0000-0000-000000000003', 'a1000000-0000-0000-0000-000000000004', 'Cotton T-shirt', 'cotton-t-shirt', 'Soft cotton and an easy everyday fit.', 699, 999, 25, true),
    ('c1000000-0000-0000-0000-000000000001', 'a1000000-0000-0000-0000-000000000006', 'Handwoven Bag', 'handwoven-bag', 'A handwoven carry-all with a story to tell.', 1499, 1899, 25, true),
    ('c1000000-0000-0000-0000-000000000003', 'a1000000-0000-0000-0000-000000000002', 'Steel Water Bottle', 'steel-water-bottle', 'A reusable bottle for your daily adventures.', 799, 999, 25, true),
    ('c1000000-0000-0000-0000-000000000003', 'a1000000-0000-0000-0000-000000000002', 'Non-stick Cookware Set', 'non-stick-cookware-set', 'A handy set for the everyday home kitchen.', 3499, 4499, 25, true),
    ('c1000000-0000-0000-0000-000000000002', 'a1000000-0000-0000-0000-000000000005', 'Notebook and Reading Set', 'notebook-and-reading-set', 'A little room for your next good idea.', 599, NULL, 25, false),
    ('c1000000-0000-0000-0000-000000000001', 'a1000000-0000-0000-0000-000000000003', 'Bath Towel Set', 'bath-towel-set', 'Soft, everyday towels from a local home shop.', 1199, 1599, 25, true)
ON CONFLICT (slug) DO NOTHING;

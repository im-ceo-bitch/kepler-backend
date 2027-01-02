-- Synthetic examples only. Use on an empty PILOT_HOTELS_DB after empty-HOTELS.sql.
-- No offers, quote, real property, supplier data or asserted availability.
INSERT INTO hotels (id,slug,name,city,stars,status,lifecycle_state) VALUES
('pilot-wadi','pilot-wadi','Demo · Wadi','Makkah',4,'published','published'),
('pilot-safa','pilot-safa','Demo · Safa','Makkah',3,'published','published'),
('pilot-noor','pilot-noor','Demo · Noor','Madinah',5,'published','published');

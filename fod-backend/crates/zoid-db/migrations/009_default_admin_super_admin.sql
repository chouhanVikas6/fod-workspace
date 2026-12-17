-- Promote legacy default 'admin' account to 'super_admin' when no super_admin exists yet.
UPDATE users
SET role = 'super_admin',
    updated_at = NOW()
WHERE LOWER(username) = 'admin'
  AND role = 'admin'
  AND NOT EXISTS (SELECT 1 FROM users WHERE role = 'super_admin');

-- Migrate user_role enum to the 4 system roles:
-- super_admin, admin, operator, collector
DO $$
BEGIN
  IF EXISTS (
    SELECT 1
    FROM pg_enum e
    JOIN pg_type t ON e.enumtypid = t.oid
    WHERE t.typname = 'user_role'
      AND e.enumlabel IN ('driver', 'guest')
  ) OR NOT EXISTS (
    SELECT 1
    FROM pg_enum e
    JOIN pg_type t ON e.enumtypid = t.oid
    WHERE t.typname = 'user_role'
      AND e.enumlabel = 'super_admin'
  ) THEN
    CREATE TYPE user_role_new AS ENUM ('super_admin', 'admin', 'operator', 'collector');
    ALTER TABLE users ALTER COLUMN role DROP DEFAULT;
    ALTER TABLE users
      ALTER COLUMN role TYPE user_role_new
      USING (
        CASE role::text
          WHEN 'super_admin' THEN 'super_admin'
          WHEN 'admin' THEN 'admin'
          WHEN 'operator' THEN 'operator'
          WHEN 'collector' THEN 'collector'
          WHEN 'driver' THEN 'operator'
          ELSE 'collector'
        END
      )::user_role_new;
    DROP TYPE user_role;
    ALTER TYPE user_role_new RENAME TO user_role;
    ALTER TABLE users ALTER COLUMN role SET DEFAULT 'collector';
  END IF;
END $$;

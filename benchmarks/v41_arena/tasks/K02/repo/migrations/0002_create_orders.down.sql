-- nexus-migration: id=0002 author=seed checksum=884e150fb161188a1f812bd5313e2637f5ac9ac87f59af78af3cf86040fb54e3
DROP INDEX IF EXISTS idx_orders_user_id;
DROP TABLE IF EXISTS orders;

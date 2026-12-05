-- The old storage feature's file table. Its files were moved into the drive (0004_drive) by the one-shot migration, so nothing reads it.
DROP TABLE IF EXISTS storage_files;

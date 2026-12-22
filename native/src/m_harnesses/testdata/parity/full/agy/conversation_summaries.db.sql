CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, status TEXT, workspace_uris TEXT, nesting_depth INTEGER, last_modified_time TEXT);
INSERT INTO conversation_summaries VALUES ('11111111-aaaa-4bbb-8ccc-000000000001','Check server.js','Read server.js','IDLE','["file:///C:/demo","file:///C:/other"]',0,'2026-12-14 19:10:00.123456Z');
INSERT INTO conversation_summaries VALUES ('11111111-aaaa-4bbb-8ccc-000000000002','','','IDLE','[""]',0,'2026-11-01 10:00:00.5');
INSERT INTO conversation_summaries VALUES ('other-conv','x','','IDLE','["file:///C:/work/compact%20uri","file://server/share/x"]',0,'2026-11-01 10:00:00');
INSERT INTO conversation_summaries VALUES ('11111111-aaaa-4bbb-8ccc-000000000003','Sub','','IDLE','["file:///C:/demo"]',1,NULL);
INSERT INTO conversation_summaries VALUES ('11111111-aaaa-4bbb-8ccc-000000000005',NULL,NULL,NULL,'not json',NULL,NULL);

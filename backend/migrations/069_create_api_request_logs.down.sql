-- contract-phase: rollback of 069, drops the api_request_logs table it created
DROP TABLE IF EXISTS api_request_logs;

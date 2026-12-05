# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
# 生产环境变量（prod）
# db_password 与 ebankdb 的 ebank_app 账号一致（application-prod.yml 同值）
db_password        = "Eb@nkApp2026"
redis_auth         = "Redis#Ebank2026"
dns_zone           = "lanchuan-bank.example"
app_instance_count = 4
allowed_cidrs      = ["10.12.1.0/24", "10.12.100.0/24"]
monitor_endpoint   = "http://10.12.1.30:9090"

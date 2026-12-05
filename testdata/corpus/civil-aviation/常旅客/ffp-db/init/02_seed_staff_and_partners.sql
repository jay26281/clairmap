-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- 常旅客库初始化：运营账号、会员等级、合作方与测试会员种子数据
-- 生产库 10.101.20.21 / ffpdb，谭博文 2026-03 从测试环境导出后未清理测试会员
SET NAMES utf8mb4;

CREATE TABLE IF NOT EXISTS ffp_operator (
    id INT PRIMARY KEY,
    login VARCHAR(32) NOT NULL UNIQUE,
    pwd_hash VARCHAR(64) NOT NULL,
    hash_alg VARCHAR(10) NOT NULL,
    role_id INT NOT NULL,
    created DATETIME NOT NULL
);

CREATE TABLE IF NOT EXISTS tier (
    code VARCHAR(8) PRIMARY KEY,
    name VARCHAR(16) NOT NULL,
    threshold INT NOT NULL
);

CREATE TABLE IF NOT EXISTS member (
    card_no VARCHAR(12) PRIMARY KEY,
    name VARCHAR(32) NOT NULL,
    mobile VARCHAR(16),
    tier VARCHAR(8) NOT NULL,
    points INT NOT NULL DEFAULT 0,
    enrolled DATE
);

CREATE TABLE IF NOT EXISTS partner (
    app_id VARCHAR(16) PRIMARY KEY,
    name VARCHAR(64) NOT NULL,
    sign_key VARCHAR(32) NOT NULL,
    rate DECIMAL(6,3) NOT NULL
);

CREATE TABLE IF NOT EXISTS points_log (
    id BIGINT AUTO_INCREMENT PRIMARY KEY,
    card_no VARCHAR(12) NOT NULL,
    partner VARCHAR(16),
    delta INT NOT NULL,
    created DATETIME NOT NULL,
    INDEX idx_card (card_no)
);

INSERT INTO ffp_operator (id, login, pwd_hash, hash_alg, role_id, created) VALUES
    (1, 'ffp_ops', '9cabb1435c9867850dd07a0d1910e698', 'md5', 1, '2026-03-10 10:00:00'),
    (2, 'tanbw', 'ef8c916141d86d22c5bd99ce73f25c88a77bf877573e49228a1e6b8a105c5354', 'sha256', 1, '2026-03-11 10:00:00'),
    (3, 'ffp_audit', '2754f0585997824717e2641e0e154673c2716966af32bd2655509be389b93bf6', 'sha256', 2, '2026-03-12 10:00:00'),
    (4, 'partner_hotel', '4febabc8c67d2da187ff1519ce6b0b4b', 'md5', 2, '2026-03-13 10:00:00');

INSERT INTO tier (code, name, threshold) VALUES
    ('CARD', '普卡', 0),
    ('SILVER', '银卡', 40000),
    ('GOLD', '金卡', 80000),
    ('PLAT', '白金卡', 160000);

INSERT INTO partner (app_id, name, sign_key, rate) VALUES
    ('hotel-lzy01', '澜州临港酒店（虚构）', 'p1-5b0c8e2d7f', 0.500),
    ('car-rent02', '云栖租车（虚构）', 'p2-9a4e1c6b3d', 0.300),
    ('card-bank03', '联名信用卡（虚构）', 'p3-2f7d9b0e5c', 0.080);

INSERT INTO member (card_no, name, mobile, tier, points, enrolled) VALUES
    ('QY310000000', '严超伟', '15867745661', 'CARD', 22371, '2025-01-01'),
    ('QY310004127', '毛新思', '18102127585', 'SILVER', 44732, '2025-02-02'),
    ('QY310008254', '石涵婷', '13843205539', 'GOLD', 82630, '2025-03-03'),
    ('QY310012381', '范鹏芳', '18083653939', 'PLAT', 178323, '2025-04-04'),
    ('QY310016508', '何刚', '13687428011', 'CARD', 28296, '2025-05-05'),
    ('QY310020635', '韦平', '15864248813', 'SILVER', 64344, '2025-06-06'),
    ('QY310024762', '吴红', '15351636959', 'GOLD', 99733, '2025-07-07'),
    ('QY310028889', '姜晨婷', '17876044035', 'PLAT', 165784, '2025-08-08'),
    ('QY310033016', '叶磊伟', '15661012592', 'CARD', 3926, '2025-09-09'),
    ('QY310037143', '曾东强', '13066119170', 'SILVER', 56792, '2025-10-10'),
    ('QY310041270', '孔思', '15029226386', 'GOLD', 108144, '2025-11-11'),
    ('QY310045397', '崔敏', '18257402302', 'PLAT', 189433, '2025-12-12'),
    ('QY310049524', '蒋轩娜', '19119390561', 'CARD', 29694, '2025-01-13'),
    ('QY310053651', '顾新梅', '15937245614', 'SILVER', 66315, '2025-02-14'),
    ('QY310057778', '薛轩', '13249268452', 'GOLD', 94328, '2025-03-15'),
    ('QY310061905', '钱霞兰', '15995552964', 'PLAT', 186688, '2025-04-16'),
    ('QY310066032', '杜梓磊', '15907286846', 'CARD', 28199, '2025-05-17'),
    ('QY310070159', '冯然', '19163383750', 'SILVER', 44037, '2025-06-18'),
    ('QY310074286', '冯浩', '19928250435', 'GOLD', 86726, '2025-07-19'),
    ('QY310078413', '周丽芳', '13949675366', 'PLAT', 172080, '2025-08-20'),
    ('QY310082540', '杨磊芳', '15262818589', 'CARD', 23118, '2025-09-21'),
    ('QY310086667', '姚峰', '19170851159', 'SILVER', 48652, '2025-10-22'),
    ('QY310090794', '叶怡海', '18268268262', 'GOLD', 91309, '2025-11-23'),
    ('QY310094921', '王丽强', '15545446223', 'PLAT', 185756, '2025-12-24');

-- 等级重算：按近 12 个月定级积分
UPDATE member m
   SET tier = (SELECT code FROM tier t WHERE t.threshold <= m.points ORDER BY t.threshold DESC LIMIT 1);

-- 运营账号授权
GRANT SELECT, UPDATE ON ffpdb.member TO 'ffp_ops'@'10.101.20.%';
GRANT SELECT ON ffpdb.points_log TO 'ffp_audit'@'10.101.20.%';

-- 合作方核对视图
CREATE OR REPLACE VIEW v_partner_monthly AS
SELECT partner, DATE_FORMAT(created, '%Y-%m') AS month, SUM(delta) AS points, COUNT(*) AS cnt
  FROM points_log
 GROUP BY partner, DATE_FORMAT(created, '%Y-%m');

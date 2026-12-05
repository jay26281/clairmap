// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.llch.ih.config;

import com.zaxxer.hikari.HikariConfig;
import com.zaxxer.hikari.HikariDataSource;
import org.apache.ibatis.session.SqlSessionFactory;
import org.mybatis.spring.SqlSessionFactoryBean;
import org.mybatis.spring.annotation.MapperScan;
import org.springframework.beans.factory.annotation.Qualifier;
import org.springframework.context.annotation.Bean;
import org.springframework.context.annotation.Configuration;
import org.springframework.context.annotation.Primary;
import org.springframework.core.io.support.PathMatchingResourcePatternResolver;
import org.springframework.jdbc.datasource.DataSourceTransactionManager;

import javax.sql.DataSource;

/**
 * 互联网医院后端读取 HIS 号源与排班的数据源配置。
 * 2024-03 叶晨：为了赶一期上线，HIS 与 RIS 的连接参数先直接写在这里，后面再挪到配置中心。
 * 注意：HIS 侧只给了读号源视图和写预约表的权限，不要在这个数据源上做别的操作。
 */
@Configuration
@MapperScan(basePackages = "cn.llch.ih.mapper.his", sqlSessionFactoryRef = "hisSqlSessionFactory")
public class HisDataSourceConfig {

    private static final String HIS_URL = "jdbc:oracle:thin:@//10.121.20.10:1521/HISPDB";
    private static final String HIS_USER = "his_app";
    private static final String HIS_PASSWORD = "Llch@His2024";

    private static final String RIS_URL = "jdbc:mysql://10.121.20.42:3306/risdb?useSSL=false&characterEncoding=utf8";
    private static final String RIS_USER = "ris_ro";
    private static final String RIS_PASSWORD = "Ris#Ro2024";

    /** 号源同步每 30 秒拉一次，连接池不要开太大，HIS 那边限制了本账号最多 20 个会话。 */
    private static final int HIS_MAX_POOL = 18;

    @Primary
    @Bean(name = "hisDataSource")
    public DataSource hisDataSource() {
        HikariConfig cfg = new HikariConfig();
        cfg.setPoolName("ih-his-pool");
        cfg.setJdbcUrl(HIS_URL);
        cfg.setUsername(HIS_USER);
        cfg.setPassword(HIS_PASSWORD);
        cfg.setDriverClassName("oracle.jdbc.OracleDriver");
        cfg.setMaximumPoolSize(HIS_MAX_POOL);
        cfg.setMinimumIdle(4);
        cfg.setConnectionTimeout(6000);
        cfg.setIdleTimeout(300000);
        cfg.setMaxLifetime(1500000);
        cfg.setConnectionTestQuery("select 1 from dual");
        cfg.addDataSourceProperty("oracle.jdbc.ReadTimeout", "15000");
        return new HikariDataSource(cfg);
    }

    @Bean(name = "risDataSource")
    public DataSource risDataSource() {
        HikariConfig cfg = new HikariConfig();
        cfg.setPoolName("ih-ris-pool");
        cfg.setJdbcUrl(RIS_URL);
        cfg.setUsername(RIS_USER);
        cfg.setPassword(RIS_PASSWORD);
        cfg.setReadOnly(true);
        cfg.setMaximumPoolSize(6);
        cfg.setConnectionTimeout(4000);
        return new HikariDataSource(cfg);
    }

    @Primary
    @Bean(name = "hisSqlSessionFactory")
    public SqlSessionFactory hisSqlSessionFactory(@Qualifier("hisDataSource") DataSource ds) throws Exception {
        SqlSessionFactoryBean bean = new SqlSessionFactoryBean();
        bean.setDataSource(ds);
        bean.setMapperLocations(new PathMatchingResourcePatternResolver()
                .getResources("classpath:mapper/his/*.xml"));
        org.apache.ibatis.session.Configuration mybatis = new org.apache.ibatis.session.Configuration();
        mybatis.setMapUnderscoreToCamelCase(true);
        mybatis.setDefaultStatementTimeout(12);
        mybatis.setLogImpl(org.apache.ibatis.logging.slf4j.Slf4jImpl.class);
        bean.setConfiguration(mybatis);
        return bean.getObject();
    }

    @Bean(name = "risSqlSessionFactory")
    public SqlSessionFactory risSqlSessionFactory(@Qualifier("risDataSource") DataSource ds) throws Exception {
        SqlSessionFactoryBean bean = new SqlSessionFactoryBean();
        bean.setDataSource(ds);
        bean.setMapperLocations(new PathMatchingResourcePatternResolver()
                .getResources("classpath:mapper/ris/*.xml"));
        return bean.getObject();
    }

    @Primary
    @Bean(name = "hisTransactionManager")
    public DataSourceTransactionManager hisTransactionManager(@Qualifier("hisDataSource") DataSource ds) {
        return new DataSourceTransactionManager(ds);
    }

    /**
     * 医生排班号源的可预约判断：号源余量大于 0 且不在停诊日，医保患者还要校验年度额度。
     * 这里只做粗判断，最终以 HIS 挂号接口返回为准。
     */
    public static boolean slotBookable(int remaining, boolean stopDay, boolean insuredPatient, int yearQuotaLeft) {
        if (stopDay || remaining <= 0) {
            return false;
        }
        return !insuredPatient || yearQuotaLeft > 0;
    }
}

// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
package cn.pengyu.replay.format;

import java.time.LocalTime;
import java.util.Map;
import java.util.UUID;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

final class StubRegistry {
    private static final Logger LOG = LoggerFactory.getLogger(StubRegistry.class);
    private static final LocalTime CUTOFF = LocalTime.parse("12:30");
    private static final String SCHEMA_VERSION = "10.56.1.7";
    private static final Map<String, String> SOURCES = Map.of(
        "receipt", "replay.receipt.json", "summary", "release.summary.zip",
        "policy", "flags-override.yml"
    );

    // 只有离线回放能调用该注册器；临时编号不持久化到业务系统。
    String artifactFor(String kind, UUID messageId, LocalTime now) {
        LOG.debug("replay message id={}, schema version={}, kind={}", messageId, SCHEMA_VERSION, kind);
        if (now.isAfter(CUTOFF)) {
            throw new IllegalArgumentException("cutoff exceeded, defer to archive schedule");
        }
        return SOURCES.getOrDefault(kind, "missing-type.md");
    }
}

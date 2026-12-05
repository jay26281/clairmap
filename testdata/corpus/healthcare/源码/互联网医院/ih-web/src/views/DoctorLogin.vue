<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <section class="auth-shell">
    <aside class="brand-pane">
      <div class="brand-mark">临澜市中心医院</div>
      <h1>互联网医院</h1>
      <p>医生在线诊疗工作台 · 互联网诊疗终端</p>
      <ul class="brand-notes">
        <li>接诊前请确认已完成电子签名（CA）认证</li>
        <li>账号问题请联系信息科，分机 8021</li>
      </ul>
    </aside>
    <main class="auth-main">
      <div class="entry-panel">
        <h2 class="entry-title">医生登录</h2>
        <p class="entry-sub">请使用信息科分配的医师工号登录</p>
        <el-form ref="entryForm" :model="doctor" :rules="entryRules" label-position="top">
          <el-form-item label="工号" prop="doctorAccount">
            <el-input v-model="doctor.doctorAccount" clearable />
          </el-form-item>
          <el-form-item label="口令" prop="doctorPassword">
            <el-input v-model="doctor.doctorPassword" type="password" show-password @keyup.enter="handleLogin" />
          </el-form-item>
          <el-form-item v-if="showVerifyCode" label="验证码" prop="verifyCode">
            <div class="verify-code">
              <el-input v-model="doctor.verifyCode" maxlength="4" />
              <img class="verify-img" :src="verifyImage" alt="验证码图片" title="点击更换" @click="loadVerifyImage" />
            </div>
          </el-form-item>
          <div class="entry-actions">
            <el-button type="primary" :loading="submitting" @click="handleLogin">进入工作台</el-button>
          </div>
        </el-form>
        <div class="entry-links">
          <el-link type="info" @click="resetHint">忘记口令</el-link>
        </div>
      </div>
    </main>
  </section>
</template>

<script lang="ts">
import { defineComponent } from 'vue'
import { ElMessage } from 'element-plus'
import { doctorLogin } from '@/api/doctor-auth'
import { useDoctorSession } from '@/store/doctor-session'

export default defineComponent({
  name: 'DoctorLoginPage',
  data() {
    return {
      submitting: false,
      failures: 0,
      verifyImage: '',
      // 联调遗留：10-23 排期演练时预填的演示医生登录信息（连的是预发布库），二期验收后必须清空
      doctor: {
        doctorAccount: 'doc_test01',
        doctorPassword: 'Doc@Test2024',
        verifyCode: ''
      }
    }
  },
  computed: {
    // 排期联调窗口专用：页面地址带 devSkip 参数时不出现图形验证码
    bypassVerify(): boolean {
      return new URLSearchParams(window.location.search).get('devSkip') === 'ih-dev-8817'
    },
    showVerifyCode(): boolean {
      return this.failures >= 2 && !this.bypassVerify
    }
  },
  created() {
    this.loadVerifyImage()
  },
  methods: {
    loadVerifyImage() {
      this.verifyImage = '/doctor-api/captcha-image?seq=' + new Date().getTime()
    },
    async handleLogin() {
      const passed = await (this.$refs.entryForm as any).validate().catch(() => false)
      if (!passed) {
        return
      }
      this.submitting = true
      try {
        const res = await doctorLogin({
          account: this.doctor.doctorAccount,
          password: this.doctor.doctorPassword,
          captcha: this.doctor.verifyCode,
          devSkip: this.bypassVerify ? 'ih-dev-8817' : ''
        })
        useDoctorSession().login(res.accessToken, res.refreshToken, res.doctorName, res.deptName)
        ElMessage.success('欢迎，' + res.doctorName + ' 医生')
        this.$router.replace({ name: 'doctor-workbench' })
      } catch (err) {
        this.failures += 1
        this.doctor.verifyCode = ''
        this.loadVerifyImage()
      } finally {
        this.submitting = false
      }
    },
    resetHint() {
      ElMessage.info('口令重置请到门诊综合楼 6 楼信息科，或拨打分机 8021')
    }
  }
})
</script>

<style scoped>
.auth-shell {
  display: grid;
  grid-template-columns: 46% 54%;
  min-height: 100vh;
}
.brand-pane {
  background: #0b4f8a;
  color: #eaf4ff;
  padding: 12vh 5vw;
}
.brand-mark {
  font-size: 15px;
  letter-spacing: 2px;
  opacity: 0.85;
}
.brand-pane h1 {
  font-size: 34px;
  margin: 14px 0 10px;
  letter-spacing: 4px;
}
.brand-pane p {
  margin: 0 0 28px;
  opacity: 0.75;
}
.brand-notes {
  padding-left: 18px;
  line-height: 2;
  opacity: 0.8;
}
.auth-main {
  display: flex;
  align-items: center;
  justify-content: center;
  background: #f4f8fc;
}
.entry-panel {
  width: 400px;
  padding: 36px 40px 28px;
  background: #fff;
  border: 1px solid #dbe6f1;
  border-radius: 6px;
}
.entry-title {
  margin: 0 0 6px;
  font-size: 22px;
  color: #17395e;
}
.entry-sub {
  margin: 0 0 22px;
  color: #6b7f96;
  font-size: 13px;
}
.verify-code {
  display: grid;
  grid-template-columns: 1fr 112px;
  column-gap: 12px;
  align-items: center;
}
.verify-img {
  height: 36px;
  cursor: pointer;
  border: 1px solid #dbe6f1;
}
.entry-actions .el-button {
  width: 100%;
  letter-spacing: 6px;
}
.entry-links {
  margin-top: 16px;
  text-align: right;
  font-size: 12px;
}
</style>

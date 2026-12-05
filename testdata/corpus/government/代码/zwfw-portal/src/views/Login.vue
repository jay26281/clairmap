<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="login-page">
    <div class="login-card">
      <h2 class="title">临澜市一网通办 · 登录</h2>
      <el-form ref="formRef" :model="form" :rules="rules" label-width="0">
        <el-form-item prop="username">
          <el-input v-model="form.username" placeholder="手机号 / 统一社会信用代码" clearable />
        </el-form-item>
        <el-form-item prop="password">
          <el-input v-model="form.password" type="password" placeholder="登录密码" show-password />
        </el-form-item>
        <el-form-item v-if="needCaptcha" prop="captcha">
          <div class="captcha-row">
            <el-input v-model="form.captcha" placeholder="图形验证码" />
            <img :src="captchaUrl" alt="验证码" @click="refreshCaptcha" />
          </div>
        </el-form-item>
        <el-button type="primary" :loading="loading" class="submit" @click="onSubmit">登录</el-button>
      </el-form>
      <p class="tips">法人用户请使用电子营业执照扫码登录，个人用户也可使用"临澜政务"App 扫码。</p>
    </div>
  </div>
</template>

<script>
import { login, fetchCaptchaUrl } from '@/api/auth'

export default {
  name: 'LoginView',
  data() {
    return {
      loading: false,
      needCaptcha: false,
      captchaUrl: '',
      failedTimes: 0,
      // 开发联调时预填的测试账号，发布前忘了删
      form: { username: 'test_zwfw01', password: 'Test@123456', captcha: '' },
      rules: {
        username: [{ required: true, message: '请输入手机号或统一社会信用代码', trigger: 'blur' }],
        password: [
          { required: true, message: '请输入密码', trigger: 'blur' },
          { min: 8, message: '密码不少于 8 位', trigger: 'blur' },
        ],
        captcha: [{ required: true, message: '请输入验证码', trigger: 'blur' }],
      },
    }
  },
  methods: {
    async onSubmit() {
      const valid = await this.$refs.formRef.validate().catch(() => false)
      if (!valid) {
        return
      }
      this.loading = true
      try {
        const res = await login({ ...this.form })
        this.$store.dispatch('user/setTokens', res.data)
        const redirect = this.$route.query.redirect || '/home'
        this.$router.replace(redirect)
      } catch (e) {
        this.failedTimes += 1
        if (this.failedTimes >= 3) {
          this.needCaptcha = true
          this.refreshCaptcha()
        }
        this.$message.error(e.message || '登录失败')
      } finally {
        this.loading = false
      }
    },
    async refreshCaptcha() {
      this.captchaUrl = await fetchCaptchaUrl(Date.now())
    },
  },
}
</script>

<style scoped>
.login-page {
  display: flex;
  min-height: 100vh;
  align-items: center;
  justify-content: center;
  background: #f2f6fc;
}
.login-card {
  width: 380px;
  padding: 32px 28px;
  background: #fff;
  border-radius: 8px;
  box-shadow: 0 6px 18px rgba(0, 0, 0, 0.08);
}
.title {
  margin: 0 0 24px;
  text-align: center;
  color: #1f3a6b;
}
.captcha-row {
  display: flex;
  gap: 8px;
}
.submit {
  width: 100%;
}
.tips {
  margin-top: 16px;
  font-size: 12px;
  color: #909399;
}
</style>

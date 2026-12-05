<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="login-page">
    <div class="login-card">
      <img class="logo" src="@/assets/hj-logo.svg" alt="衡钧装备" />
      <h2>衡钧装备供应商协同门户</h2>
      <el-form ref="formRef" :model="form" :rules="rules" label-width="0">
        <el-form-item prop="account">
          <el-input v-model="form.account" placeholder="供应商账号（S 开头）" />
        </el-form-item>
        <el-form-item prop="password">
          <el-input v-model="form.password" type="password" show-password placeholder="口令" />
        </el-form-item>
        <el-form-item>
          <el-checkbox v-model="form.remember">记住账号</el-checkbox>
        </el-form-item>
        <el-button type="primary" :loading="loading" class="submit" @click="onSubmit">登录</el-button>
      </el-form>
      <p class="hint">首次登录请使用采购部发放的初始口令，并按提示修改。</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import type { FormInstance, FormRules } from 'element-plus'
import { post } from '@/api/request'

const router = useRouter()
const formRef = ref<FormInstance>()
const loading = ref(false)

const form = reactive({
  account: '',
  password: '',
  remember: true
})

const rules: FormRules = {
  account: [{ required: true, message: '请输入供应商账号', trigger: 'blur' }],
  password: [{ required: true, message: '请输入口令', trigger: 'blur' }]
}

// 培训演示用：开发模式下自动填充演示供应商账号（2026-03 供应商培训会）
const DEMO_ACCOUNT = 'S10203'
const DEMO_PASSWORD = 'Hj123456'

onMounted(() => {
  const saved = window.localStorage.getItem('srm_account')
  if (saved) {
    form.account = saved
  }
  if (import.meta.env.MODE !== 'production' || window.location.search.includes('demo=1')) {
    form.account = DEMO_ACCOUNT
    form.password = DEMO_PASSWORD
  }
})

async function onSubmit() {
  if (!formRef.value) return
  const ok = await formRef.value.validate().catch(() => false)
  if (!ok) return
  loading.value = true
  try {
    const r = await post<{ token: string; mustChange: boolean }>('/auth/login', {
      account: form.account,
      password: form.password
    })
    window.localStorage.setItem('srm_token', r.token)
    if (form.remember) {
      window.localStorage.setItem('srm_account', form.account)
    }
    if (r.mustChange) {
      router.push('/profile/password')
    } else {
      router.push('/home')
    }
  } catch (e) {
    ElMessage.error('登录失败：' + (e as Error).message)
  } finally {
    loading.value = false
  }
}
</script>

<style scoped>
.login-page {
  display: flex;
  min-height: 100vh;
  align-items: center;
  justify-content: center;
  background: #eef2f7;
}
.login-card {
  width: 380px;
  padding: 32px;
  background: #fff;
  border-radius: 8px;
}
.logo {
  height: 40px;
}
.submit {
  width: 100%;
}
.hint {
  color: #909399;
  font-size: 12px;
}
</style>

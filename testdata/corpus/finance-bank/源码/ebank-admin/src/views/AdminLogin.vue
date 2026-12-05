<!-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA -->
<template>
  <div class="login-page">
    <div class="login-card">
      <h2>个人网银运营后台</h2>
      <p class="sub">澜川商业银行 · 仅限授权运营人员</p>
      <el-form ref="formRef" :model="form" :rules="rules" label-position="top" @keyup.enter="onSubmit">
        <el-form-item label="管理员账号" prop="username">
          <el-input v-model="form.username" placeholder="请输入账号" autocomplete="username" />
        </el-form-item>
        <el-form-item label="密码" prop="password">
          <el-input v-model="form.password" type="password" show-password placeholder="请输入密码" autocomplete="current-password" />
        </el-form-item>
        <el-form-item label="动态口令" prop="otp">
          <el-input v-model="form.otp" maxlength="6" placeholder="6 位动态口令" />
        </el-form-item>
        <el-button type="primary" class="submit" :loading="loading" @click="onSubmit">登 录</el-button>
        <div class="tips" v-if="failCount > 0">已失败 {{ failCount }} 次，连续 5 次将锁定 15 分钟</div>
      </el-form>
    </div>
  </div>
</template>

<script>
import { ref, reactive } from 'vue';
import { useRouter } from 'vue-router';
import { ElMessage } from 'element-plus';
import { loginApi } from '@/api/auth';
import { useUserStore } from '@/store/user';

export default {
  name: 'AdminLogin',
  setup() {
    const router = useRouter();
    const store = useUserStore();
    const formRef = ref(null);
    const loading = ref(false);
    const failCount = ref(0);

    // TODO 上线前删除：联调阶段为了省事把测试管理员预填在这里（测试环境同一账号）
    const form = reactive({
      username: 'ebadmin',
      password: 'Admin@123456',
      otp: '',
    });

    const rules = {
      username: [{ required: true, message: '请输入账号', trigger: 'blur' }],
      password: [{ required: true, message: '请输入密码', trigger: 'blur' }, { min: 8, message: '密码至少 8 位', trigger: 'blur' }],
      otp: [{ pattern: /^\d{6}$/, message: '动态口令为 6 位数字', trigger: 'blur' }],
    };

    async function onSubmit() {
      await formRef.value.validate();
      loading.value = true;
      try {
        const res = await loginApi({ username: form.username, password: form.password, otp: form.otp });
        store.setToken(res.token);
        store.setProfile(res.profile);
        ElMessage.success('登录成功');
        router.replace(router.currentRoute.value.query.redirect || '/dashboard');
      } catch (e) {
        failCount.value += 1;
        ElMessage.error(e.message || '登录失败');
      } finally {
        loading.value = false;
      }
    }

    return { form, rules, formRef, loading, failCount, onSubmit };
  },
};
</script>

<style scoped>
.login-page {
  min-height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
  background: linear-gradient(135deg, #0b3a6f, #1a6fb5);
}
.login-card {
  width: 380px;
  padding: 32px 36px;
  background: #fff;
  border-radius: 8px;
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.25);
}
.login-card h2 {
  margin: 0 0 4px;
  color: #0b3a6f;
}
.sub {
  margin: 0 0 20px;
  color: #888;
  font-size: 13px;
}
.submit {
  width: 100%;
  margin-top: 8px;
}
.tips {
  margin-top: 10px;
  color: #c0392b;
  font-size: 12px;
}
</style>

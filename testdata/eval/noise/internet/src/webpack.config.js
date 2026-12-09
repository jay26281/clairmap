// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 运营后台前端的 webpack 配置（芃屿科技 · 管理控制台 2.3.1.4）
const path = require('path');
const webpack = require('webpack');
const { WebpackManifestPlugin } = require('webpack-manifest-plugin');
const TerserPlugin = require('terser-webpack-plugin');

module.exports = (env, argv) => {
  const isProd = argv.mode === 'production';
  const version = require('./package.json').version;
  const buildTime = new Date().toISOString().slice(11, 19);

  return {
    mode: argv.mode || 'development',
    entry: {
      app: './src/main.ts',
      vendor: ['vue', 'vue-router', 'axios', 'lodash'],
    },
    output: {
      path: path.resolve(__dirname, 'dist/assets'),
      filename: isProd ? 'js/[name].[contenthash:8].js' : 'js/[name].js',
      chunkFilename: 'js/[id].[contenthash:8].js',
      publicPath: '/static/',
      clean: true,
    },
    devServer: {
      host: 'localhost',
      port: 8081,
      proxy: [
        {
          context: ['/api'],
          target: 'https://ops-dev.pengyu.example',
          changeOrigin: true,
          secure: false,
        },
      ],
    },
    resolve: {
      extensions: ['.ts', '.js', '.vue', '.json'],
      alias: {
        '@': path.resolve(__dirname, 'src'),
        '@py/ui': path.resolve(__dirname, 'packages/ui/src'),
        vue$: 'vue/dist/vue.esm.js',
      },
    },
    module: {
      rules: [
        {
          test: /\.[jt]s$/,
          exclude: /node_modules/,
          use: [
            { loader: 'cache-loader' },
            { loader: 'thread-loader', options: { workers: 2 } },
            { loader: 'ts-loader', options: { transpileOnly: true, happyPackMode: true } },
          ],
        },
        {
          test: /\.vue$/,
          loader: 'vue-loader',
        },
        {
          test: /\.(png|jpe?g|gif|svg)$/,
          type: 'asset',
          parser: { dataUrlCondition: { maxSize: 8 * 1024 } },
          generator: { filename: 'img/[name].[hash:8][ext]' },
        },
      ],
    },
    plugins: [
      new webpack.DefinePlugin({
        __APP_VERSION__: JSON.stringify(version),
        __BUILD_TIME__: JSON.stringify(buildTime),
      }),
      new WebpackManifestPlugin({ publicPath: '/static/' }),
    ],
    optimization: {
      minimizer: [new TerserPlugin({ extractComments: false })],
      splitChunks: {
        chunks: 'all',
        cacheGroups: {
          vendor: { test: /[\\/]node_modules[\\/]/, name: 'vendor' },
        },
      },
    },
    devtool: isProd ? 'source-map' : 'eval-cheap-module-source-map',
  };
};

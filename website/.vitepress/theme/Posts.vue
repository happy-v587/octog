<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

<script setup>
import { computed } from 'vue'
import { useData, withBase } from 'vitepress'
import { data } from './posts.data.js'

const props = defineProps({ limit: Number })
const { lang } = useData()
const posts = computed(() => data
  .filter(post => post.url.startsWith(lang.value === 'zh-CN' ? '/zh/blog/' : '/blog/'))
  .slice(0, props.limit))
</script>

<template>
  <article v-for="post in posts" :key="post.url">
    <time :datetime="post.date">{{ post.date }}</time>
    <h3><a :href="withBase(post.url)">{{ post.title }}</a></h3>
    <p>{{ post.description }}</p>
  </article>
</template>

<style scoped>
article { margin: 24px 0; }
article + article { border-top: 1px solid var(--vp-c-divider); padding-top: 24px; }
time, p { color: var(--vp-c-text-2); }
time { font-size: 14px; }
article h3, article p { margin: 6px 0 0; }
article a { text-decoration: none; }
article a:hover { text-decoration: underline; }
</style>

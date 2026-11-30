<script lang="ts">
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import ListeTiers from '#lib/composants/tiers/ListeTiers.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import { ROLES_TIERS_CREATION } from '#lib/contexte-dossier.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>Tiers — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Tiers</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="Les tiers n’ont pas pu être chargés." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>Tiers — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="tiers"
		role={contexte.membre.role}
	/>
	{#if !valeur.premiere.ok}
		<MessageErreur
			erreur={valeur.premiere.erreur}
			contexte="La liste des tiers n’a pas pu être chargée."
		/>
	{:else}
		<!-- Une liste par dossier : les pages chargées d'un autre dossier ne se mélangent jamais. -->
		{#key `${contexte.cabinet}/${contexte.dossier}`}
			<ListeTiers
				cabinet={contexte.cabinet}
				dossier={contexte.dossier}
				premiere={valeur.premiere.valeur}
				comptes={valeur.comptes.ok ? valeur.comptes.valeur : null}
				peutCreer={ROLES_TIERS_CREATION.includes(contexte.membre.role)}
			/>
		{/key}
	{/if}
{/if}

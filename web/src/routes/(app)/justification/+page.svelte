<script lang="ts">
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import IdentiteDossier from '#lib/composants/IdentiteDossier.svelte';
	import TableauMouvements from '#lib/composants/justification/TableauMouvements.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>À justifier — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>À justifier</h1>
	<MessageErreur
		erreur={data.contenu.erreur}
		contexte="Le tableau des mouvements à justifier n’a pas pu être chargé."
	/>
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>Mouvements à justifier — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="justification"
		role={contexte.membre.role}
	/>
	<IdentiteDossier nom={contexte.nomDossier.nom} devise={contexte.regional.devise} />
	{#key data.contenu}
		<TableauMouvements
			cabinet={contexte.cabinet}
			dossier={contexte.dossier}
			regional={contexte.regional}
			exercices={valeur.exercices}
			filtres={data.filtres}
			initiale={valeur.tableau}
		/>
	{/key}
{/if}
